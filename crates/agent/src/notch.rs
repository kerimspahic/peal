//! The black shape around the MacBook notch, drawn with Core Animation in a
//! borderless panel that sits above the menu bar on every Space.
//!
//! Everything is laid out on one fixed canvas whose top centre is the
//! notch's top centre. The window is resized to show only the part in use
//! (the wings, an arrival, or the open panel) so clicks anywhere else reach
//! the app underneath.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    sel,
};
use objc2_app_kit::{
    NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
    NSAccessibilityPostNotificationWithUserInfo, NSAccessibilityPriorityKey,
    NSAccessibilityPriorityLevel, NSAppearance, NSAppearanceCustomization,
    NSAppearanceNameDarkAqua, NSApplication, NSBackingStoreType, NSBitmapImageFileType,
    NSBitmapImageRep, NSButton, NSCellImagePosition, NSColor, NSControl, NSControlSize,
    NSControlStateValueOff, NSControlStateValueOn, NSDragOperation, NSDraggingContext,
    NSDraggingInfo, NSDraggingItem, NSDraggingSession, NSDraggingSource, NSEvent, NSEventType,
    NSFilePromiseReceiver, NSFocusRingType, NSFont, NSFontAttributeName, NSFontWeightBold,
    NSFontWeightRegular, NSFontWeightSemibold, NSForegroundColorAttributeName, NSGlassEffectView,
    NSImage, NSImageScaling, NSImageSymbolConfiguration, NSImageView, NSLineBreakMode,
    NSMainMenuWindowLevel, NSMenu, NSMenuItem, NSPanel, NSPasteboard, NSPasteboardItem,
    NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
    NSPasteboardURLReadingFileURLsOnlyKey, NSPasteboardWriting, NSPopUpButton, NSResponder,
    NSScreen, NSScrollView, NSScrollerStyle, NSSegmentSwitchTracking, NSSegmentedControl, NSSound,
    NSStringDrawing, NSSwitch, NSTextAlignment, NSTextField, NSTrackingArea, NSTrackingAreaOptions,
    NSView, NSWindow, NSWindowCollectionBehavior, NSWindowOrderingMode, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_core_foundation::{CFRetained, CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGMutablePath, CGPath};
use objc2_foundation::{
    NSArray, NSAttributedString, NSCopying, NSData, NSDictionary, NSMutableAttributedString,
    NSNumber, NSOperationQueue, NSRange, NSString, NSURL, NSValue, ns_string,
};
use objc2_quartz_core::{
    CABasicAnimation, CACurrentMediaTime, CALayer, CAMediaTiming, CAMediaTimingFunction,
    CAShapeLayer, CASpringAnimation, CATextLayer, CATransaction, CATransform3D, CATransition,
    NSValueCATransform3DAdditions, kCAAlignmentLeft, kCACornerCurveContinuous,
    kCAFillModeBackwards, kCAGravityResizeAspect, kCAGravityResizeAspectFill, kCALineCapRound,
    kCALineJoinRound, kCAMediaTimingFunctionEaseInEaseOut, kCAMediaTimingFunctionEaseOut,
    kCAMediaTimingFunctionLinear, kCATransitionFromBottom, kCATransitionFromTop, kCATransitionPush,
};

use peal_proto::Decision;

use crate::banner::{Activate, Banner, Glyph, Image, Origin, Sound};
use crate::claude::{self, Ask, StepState, TodoState};
use crate::config::{
    self, Accent, Change, Config, Event as RuleEvent, NoNotch, OpenOn, Rule, RuleChange, Show,
    Switch, Theme,
};
use crate::guard::Lane;
use crate::panel_view::{
    self, ApprovalView, Drawer, Group, MusicView, PanelView, RowView, Step, Tab, Tone,
};
use crate::shelf::{self, Shelf};
use crate::store::{
    AwakeRow, KeepAwake, Left, Lid, NotchModel, PanelModel, Right, SessionRow, SessionState, Status,
};
use crate::theme::{self, Fill, Paint, Palette};
use crate::usage::UsageView;

/// The concave flare where the shape meets the menu bar.
const EAR: CGFloat = 6.0;
/// A continuous corner spans this many times its nominal radius...
const CORNER_EXTENT: CGFloat = 1.25;
/// ...with its control points this far along, from the corner.
const CORNER_PULL: CGFloat = 0.25;
/// Each wing. Much wider and the wings start covering app menus.
const WING: CGFloat = 74.0;
/// Both wings lay out from their outer edge, this far in, so the two sides
/// mirror each other whatever they hold. At 10 pt, "2 working" no longer
/// fits beside the camera.
const INSET: CGFloat = 8.0;
/// Allow always names its rule; a long one is cut in the middle here.
const ALWAYS_MAX_WIDTH: CGFloat = 150.0;
const ICON: CGFloat = 20.0;
const DOT: CGFloat = 7.0;
const RIPPLE_GAP: CGFloat = 2.0;
const CHECK: CGFloat = 9.0;
/// Between a status mark and its count.
const MARK_GAP: CGFloat = 4.0;
/// Between the waiting count and the working one beside it.
const PAIR_GAP: CGFloat = 8.0;
/// Between the art and the meter, when they share the left wing.
const ART_GAP: CGFloat = 6.0;
/// 11 pt keeps "2 waiting" inside the wing; 12 pt needs about 85 pt.
const LABEL_SIZE: CGFloat = 11.0;
const BAR_WIDTH: CGFloat = 3.0;
const BAR_GAP: CGFloat = 2.5;
const BAR_HEIGHT: CGFloat = 13.0;
/// How far wing content slides out from under the camera as it appears.
const SLIDE: f64 = 8.0;
const PANEL_WIDTH: CGFloat = 580.0;
const PANEL_RADIUS: CGFloat = 26.0;
/// Above and below a row's name and title: a request's card has more room
/// than the rows that lie flat.
const CARD_PAD: CGFloat = 10.0;
const FLAT_PAD: CGFloat = 7.0;
const FLAT_RADIUS: CGFloat = 8.0;
/// A row's name, and its title and status under it.
const ROW_LINES: CGFloat = 34.0;
/// A row's quiet third line.
const QUIET_LINE: CGFloat = 16.0;
const COMPACT_ROW: CGFloat = 28.0;
const CARD_GAP: CGFloat = 8.0;
const FLAT_GAP: CGFloat = 1.0;
const GROUP_HEAD: CGFloat = 30.0;
const MORE_ROW: CGFloat = 28.0;
const KEYS_ROW: CGFloat = 24.0;
/// Where a row's text starts, past its status mark.
const TEXT_X: CGFloat = 30.0;
/// The quiet ring around the dot of a session that waits on you.
const HALO: CGFloat = 2.5;
/// Section and lane labels.
const HEADING_SIZE: CGFloat = 11.5;
const HOVER_FADE: f64 = 0.12;
/// The moon and the arrow.
const ACT: CGFloat = 28.0;
/// Inside a request's box.
const BOX_PAD: CGFloat = 8.0;
const BOX_LINE: CGFloat = 15.0;
const LANE_MAX: CGFloat = 160.0;
/// A run's buttons under its head.
const RUN_BAR: CGFloat = 34.0;
/// The model and subagent chips beside a row's name.
const CHIP_HEIGHT: CGFloat = 18.0;
pub const ARRIVAL_WIDTH: CGFloat = 360.0;
/// A request dropped down with its answers: narrower than the panel, so it
/// covers less of what you were doing.
const ASK_WIDTH: CGFloat = 500.0;
/// A click already under way as a request drops down, or as the next one
/// takes its place, must not answer it unread.
const ASK_SETTLE: Duration = Duration::from_millis(500);
const ARRIVAL_DEPTH: CGFloat = 52.0;
const ARRIVAL_RADIUS: CGFloat = 22.0;
/// The countdown along an arrival's bottom edge.
const COUNTDOWN_HEIGHT: CGFloat = 2.0;
/// Rows of a panel that has just opened land this far apart.
const ROW_STAGGER: f64 = 0.03;
/// Long enough to cross the gap between the wing and the opening panel.
const CLOSE_DELAY: Duration = Duration::from_millis(350);
/// After a click shrank the panel away from the cursor: long enough to see
/// what the click did.
const SHRUNK_CLOSE_DELAY: Duration = Duration::from_millis(1600);
const CANVAS_WIDTH: CGFloat = PANEL_WIDTH + 2.0 * EAR;
const CANVAS_HEIGHT: CGFloat = 800.0;
/// Comfortably wider than the rim Liquid Glass draws at its own edge.
const GLASS_OVERHANG: CGFloat = 40.0;
/// The most lines a row's command or question wraps to, room permitting.
const DETAIL_LINES: isize = 6;
/// Laid out at most; anything longer can't be read in the notch, so it
/// can't be allowed from there.
const DETAIL_CHARS: usize = 20_000;
/// A command taller than its box scrolls, and the scroller takes this much
/// of the box's width.
const SCROLLER: CGFloat = 11.0;
/// One line of the 12 pt monospaced detail.
const DETAIL_LINE: CGFloat = 15.0;
/// Springs as SwiftUI states them, converted with
/// stiffness = (2π / response)², damping = 4π · ratio / response.
/// Growing: response 0.45 s, ratio 0.82, a touch of overshoot.
const STIFFNESS: CGFloat = 195.0;
const DAMPING: CGFloat = 22.9;
/// Shrinking: response 0.42 s, critically damped, so a closing panel settles
/// into the wings without bouncing past them.
const SHRINK_STIFFNESS: CGFloat = 224.0;
const SHRINK_DAMPING: CGFloat = 29.9;
/// Both springs are within half a point by then; their own settling time
/// runs longer, and the window ignores the mouse until a spring finishes.
const SPRING_TIME: f64 = 0.7;
/// The shape leads; content follows once there is room for it.
const CONTENT_DELAY: f64 = 0.06;
const CONTENT_IN: f64 = 0.26;
const CONTENT_OUT: f64 = 0.14;

/// A shelf item under the notch, and the room around it in the sliver.
const TILE_WIDTH: CGFloat = 64.0;
const TILE_HEIGHT: CGFloat = 48.0;
const TILE_GAP: CGFloat = 8.0;
const SLIVER_SIDE: CGFloat = 10.0;
/// Below the camera's row, so nothing in the sliver is behind the housing.
const SLIVER_TOP: CGFloat = 6.0;
const SLIVER_RADIUS: CGFloat = 18.0;
const SHELF_ROW: CGFloat = 44.0;

const ART_PLACEHOLDER: u32 = 0x23272F;
const QUESTION: u32 = 0xF2C14E;
/// A run's branch chip.
const BRANCH_FILL: u32 = 0x16263F;
const BRANCH_TEXT: u32 = 0x9EC1F7;

const KEY_RETURN: u16 = 36;
const KEY_1: u16 = 18;
const KEY_2: u16 = 19;
const KEY_3: u16 = 20;
const KEY_4: u16 = 21;
const KEY_ENTER: u16 = 76;
const KEY_ESCAPE: u16 = 53;
const KEY_DOWN: u16 = 125;
const KEY_UP: u16 = 126;

/// Things that happen to the notch, all handled on the main thread.
#[derive(Debug, Clone)]
pub enum Event {
    Entered,
    Moved,
    Exited,
    Clicked,
    Shortcut,
    /// ⌃⌥N: the New session tab, ready to type.
    NewSession,
    Key(u16),
    ResignedKey,
    CloseIfOutside(u64),
    ArrivalDone(u64),
    Tick(u64),
    Action(Action),
    /// A click while the panel was still opening, where the window had it.
    HeldClick(CGPoint),
    /// A drag carrying something the shelf can hold is over the notch, or
    /// has left it.
    DragOver(bool),
    /// What a drag left on the notch: each file, and whether Peal saved it.
    Dropped(Vec<(PathBuf, bool)>),
    /// A shelf item was dragged out, and whether something took it.
    DraggedOut(u64, bool),
    /// ⌃⌥W: wake me on the session the keyboard is on, or the one working,
    /// or off.
    Wake,
    /// Something is being dragged in another app, or the drag has ended.
    Dragging(bool),
    /// A little after a drag ended, once any drop on the notch is done.
    DragSettled,
    /// The cursor has rested on something with a hint.
    Hint(u64),
}

#[derive(Debug, Clone)]
pub enum Action {
    ShowSessions,
    ShowMusic,
    Close,
    /// The session the button was drawn for.
    OpenSession(String),
    /// A click on a session's row, outside its buttons.
    Row(String),
    /// One Allow for every session in the set, and the request each had.
    AllowAll(Vec<(String, u64)>),
    UsageMenu,
    /// The session and request the button was drawn for, captured at the
    /// click: the panel can be rebuilt before the click is handled.
    Allow(String, u64),
    AllowAlways(String, u64),
    Deny(String, u64),
    /// A question's option, by its place.
    AnswerQuestion(String, u64, usize),
    /// On to the next question, or send the answers after the last.
    QuestionNext(String, u64),
    QuestionBack(String, u64),
    ApproveAcceptEdits(String, u64),
    KeepPlanning(String, u64),
    PlayPause,
    Next,
    Previous,
    OpenSpotify,
    Settings,
    Toggle(usize, bool),
    OpenOn(usize),
    Theme(usize),
    Accent(usize),
    NoNotch(usize),
    /// A cell of the Alerts table, by the event's index: the segment, the
    /// item or the tick picked.
    RuleShow(usize, usize),
    RuleSeconds(usize, usize),
    RuleSound(usize, usize),
    RuleThrough(usize, bool),
    QuietFrom(usize),
    QuietTo(usize),
    /// General, or Guard.
    SettingsPage(usize),
    /// Add Peal's lines to zsh, or take them out.
    Shell(bool),
    ShellChanged,
    /// A lane, and the rule picked for it.
    Guard(usize, usize),
    Reveal,
    RevealLog,
    Quit,
    Update,
    CheckUpdate,
    ReleaseNotes,
    /// + New: the form in the drawer, opened or closed.
    ShowNew,
    /// A project chip, by its place in the list.
    DispatchProject(usize),
    DispatchMode(usize),
    DispatchWorktree,
    DispatchStart,
    Run(String, RunAct),
    AwakeMenu,
    /// A keep-awake menu item: `off`, `for:<seconds>`, `all`, or
    /// `session:<id>`.
    KeepAwake(String),
    ShowShelf,
    ShelfPin(u64, bool),
    ShelfCopy(u64),
    ShelfReveal(u64),
    ShelfRemove(u64),
    /// A row's moon: wake me on it, or off.
    Wake(String),
    StopWake,
    /// The wake me chip: its drawer, opened or closed.
    WakeDrawer,
    /// "+N more": every working and finished row, or a screenful again.
    ShowAll,
    SlowAfter(usize),
    /// The programs never reported, as typed.
    Ignore(String),
    /// An Alerts picker, by its tag, and the segments now selected.
    Alert(usize, Vec<usize>),
}

/// The Alerts page's pickers: what each holds, what it offers, and how a
/// choice reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlertPicker {
    PillSeconds,
    Session,
    Week,
    Battery,
    LidSleepsAt,
    ClayAt,
}

impl AlertPicker {
    const ALL: [AlertPicker; 6] = [
        AlertPicker::PillSeconds,
        AlertPicker::Session,
        AlertPicker::Week,
        AlertPicker::Battery,
        AlertPicker::LidSleepsAt,
        AlertPicker::ClayAt,
    ];

    /// Several can be on at once, or none, which is off.
    fn multi(self) -> bool {
        matches!(
            self,
            AlertPicker::Session | AlertPicker::Week | AlertPicker::Battery
        )
    }

    /// What it holds now, in the file's terms.
    fn current(self, config: &Config) -> Vec<f64> {
        let (a, w) = (&config.arrivals, &config.warnings);
        let percents = |at: &[u8]| at.iter().map(|p| f64::from(*p)).collect();
        match self {
            // "Same" as the notch is 0.
            AlertPicker::PillSeconds => vec![a.pill_seconds.unwrap_or(0.0)],
            AlertPicker::Session => percents(&w.session),
            AlertPicker::Week => percents(&w.week),
            AlertPicker::Battery => percents(&w.battery),
            AlertPicker::LidSleepsAt => vec![f64::from(w.lid_sleeps_at)],
            AlertPicker::ClayAt => vec![f64::from(w.clay_at)],
        }
    }

    /// The segments: Settings' choices, and any other value the file holds,
    /// so an edit by hand shows rather than vanishing.
    fn choices(self, config: &Config) -> Vec<f64> {
        let percents = |at: &[u8]| at.iter().map(|p| f64::from(*p)).collect::<Vec<_>>();
        let mut choices = match self {
            AlertPicker::PillSeconds => std::iter::once(0.0).chain(config::PILL_SECONDS).collect(),
            AlertPicker::Session => percents(&config::SESSION_AT),
            AlertPicker::Week => percents(&config::WEEK_AT),
            AlertPicker::Battery => percents(&config::BATTERY_AT),
            AlertPicker::LidSleepsAt => percents(&config::LID_AT),
            AlertPicker::ClayAt => percents(&config::CLAY_AT),
        };
        for value in self.current(config) {
            if value.is_finite() && !choices.contains(&value) {
                choices.push(value);
            }
        }
        choices.sort_by(|a, b| a.total_cmp(b));
        // A battery runs down: the first warning is the highest.
        if self == AlertPicker::Battery {
            choices.reverse();
        }
        choices
    }

    fn label(self, value: f64) -> String {
        match self {
            AlertPicker::PillSeconds if value == 0.0 => "Same".into(),
            AlertPicker::PillSeconds => format!("{value} s"),
            _ => format!("{value}%"),
        }
    }

    fn change(self, picked: Vec<f64>) -> Option<config::Alert> {
        use config::Alert;
        let one = picked.first().copied();
        let percents = || picked.iter().map(|p| *p as u8).collect::<Vec<_>>();
        Some(match self {
            AlertPicker::PillSeconds => Alert::PillSeconds(Some(one?).filter(|s| *s > 0.0)),
            AlertPicker::Session => Alert::Session(percents()),
            AlertPicker::Week => Alert::Week(percents()),
            AlertPicker::Battery => Alert::Battery(percents()),
            AlertPicker::LidSleepsAt => Alert::LidSleepsAt(one? as u8),
            AlertPicker::ClayAt => Alert::ClayAt(one? as u8),
        })
    }
}

/// A settings row: its title, quiet line, control, and what it does.
type ControlRow<'a> = (&'a str, &'a str, Retained<NSView>, &'a str);

/// Settings' pages, in the order of their tabs.
const SETTINGS_PAGES: [&str; 6] = ["General", "Claude", "Alerts", "Guard", "Commands", "About"];
const ABOUT_PAGE: usize = 5;

/// What a dispatched run's buttons do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunAct {
    Stop,
    Terminal,
    VsCode,
    Reveal,
}

/// What the owner should do after an event, because it reaches outside the
/// notch.
pub enum Effect {
    Activate(Activate),
    Spotify(&'static str),
    Answer {
        session: String,
        request: u64,
        decision: Decision,
    },
    /// Plain Allow for each of these sessions and requests.
    AnswerAll(Vec<(String, u64)>),
    Configure(Change),
    RevealConfig,
    RevealLog,
    Quit,
    Update,
    ReleaseNotes(String),
    /// Look for a newer release now.
    CheckUpdate,
    KeepAwake(Option<KeepAwake>),
    AddAwake(Duration),
    Lid(Lid),
    Dispatch {
        folder: String,
        prompt: String,
        mode: &'static str,
        /// On a branch of its own, in a worktree.
        worktree: bool,
    },
    /// A button of a dispatched run, by its session.
    Run(String, RunAct),
    /// The usage strip opened: fresh numbers for it.
    FetchUsage,
    /// Wake me on this session, or off.
    Wake(Option<String>),
}

/// What a row of the Alerts table offers under "Shows as". A helper
/// finishing never drops down: it ripples.
fn rule_shows(event: RuleEvent) -> &'static [(Show, &'static str)] {
    if event == RuleEvent::Helper {
        &[(Show::DropDown, "Ripple"), (Show::Quiet, "Quiet")]
    } else {
        &[
            (Show::DropDown, "Drop down"),
            (Show::Banner, "Banner"),
            (Show::Quiet, "Quiet"),
        ]
    }
}

/// How long an event stays down from the notch.
fn shown_seconds(config: &Config, event: RuleEvent) -> f64 {
    if config.answers(event) {
        config.rules.seconds_to_answer(event)
    } else {
        config.rules.seconds(event)
    }
}

/// Settings' lengths, and the file's own if it's another.
fn rule_seconds(config: &Config, event: RuleEvent) -> Vec<f64> {
    let mut choices = if config.answers(event) {
        config::ANSWER_SECONDS.to_vec()
    } else {
        config::RULE_SECONDS.to_vec()
    };
    let current = shown_seconds(config, event);
    if !choices.contains(&current) {
        choices.push(current);
        choices.sort_by(|a, b| a.total_cmp(b));
    }
    choices
}

/// Every hour, and the file's own time if it's between them.
fn quiet_times(current: &str) -> Vec<String> {
    let mut times: Vec<String> = (0..24).map(|h| format!("{h:02}:00")).collect();
    if let Some(minute) = config::minutes(current) {
        let time = format!("{:02}:{:02}", minute / 60, minute % 60);
        if !times.contains(&time) {
            times.push(time);
            times.sort();
        }
    }
    times
}

/// How a row of the table is named, and what it covers.
fn rule_name(event: RuleEvent) -> (&'static str, &'static str) {
    match event {
        RuleEvent::Approval => ("Approval", "A tool call waiting for Allow or Deny."),
        RuleEvent::Question => ("Question", "Claude asks you to pick, or to approve a plan."),
        RuleEvent::Waiting => ("Waiting for you", "A session idle until you type."),
        RuleEvent::Finished => ("Finished", "A session's turn ended."),
        RuleEvent::Helper => (
            "Helper finished",
            "One of a session's subagents finished: a soft sound and a ripple in the wing.",
        ),
        RuleEvent::Track => ("Spotify track", "A new track, or playback resumed."),
        RuleEvent::CommandPassed => ("Command passed", "A slow terminal command that ended well."),
        RuleEvent::CommandFailed => ("Command failed", "A slow terminal command that failed."),
        RuleEvent::Notify => ("peal notify", "Anything you run that calls peal notify."),
        RuleEvent::Peal => (
            "Peal's own",
            "Usage near a limit, the battery while kept awake, a sign-in that ended, updates.",
        ),
    }
}
const OPEN_ON: [OpenOn; 3] = [OpenOn::Hover, OpenOn::Click, OpenOn::Shortcut];
const NO_NOTCH: [NoNotch; 3] = [NoNotch::Pill, NoNotch::Banners, NoNotch::Off];
const ACCENTS: [Accent; 2] = [Accent::Theme, Accent::System];

/// The choices a lane offers, in segment order. What can't be undone is
/// never allowed unasked, so it doesn't offer Allow.
fn guard_rules(lane: Lane) -> &'static [Rule] {
    match lane {
        Lane::CantUndo => &[Rule::Ask, Rule::TouchId],
        _ => &[Rule::Allow, Rule::Ask, Rule::TouchId],
    }
}

fn sound_choices() -> impl Iterator<Item = &'static str> {
    std::iter::once(config::NO_SOUND).chain(config::SOUNDS.iter().copied())
}

thread_local! {
    /// Only while the shortcut has the panel open. A panel that could always
    /// become key would take the keyboard from your app on every click.
    static KEYABLE: Cell<bool> = const { Cell::new(false) };
    static TOKENS: Cell<u64> = const { Cell::new(0) };
    /// Until when the panel is growing open: its content is still springing
    /// up from smaller, so where a click lands isn't yet where it looks. A
    /// deadline, so a landing that never reports can't swallow clicks.
    static OPENING: Cell<Option<Instant>> = const { Cell::new(None) };
    /// A shelf item is being dragged out: the panel it came from stays
    /// until it lands, and the sliver isn't redrawn under it.
    static DRAGGING_OUT: Cell<bool> = const { Cell::new(false) };
    /// Where promised files are written as they arrive.
    static PROMISES: Retained<NSOperationQueue> = NSOperationQueue::new();
    /// The mouse button is down and moving in another app.
    static ANY_DRAG: Cell<bool> = const { Cell::new(false) };
}

/// A window that ignores the mouse takes no drops either, which is what the
/// bare notch does with "Opens when you: Shortcut". So drags anywhere are
/// watched, and the notch listens while one is under way. Once per launch:
/// the monitor outlives a notch rebuilt for a new screen.
pub fn watch_drags() {
    let handler = RcBlock::new(|event: std::ptr::NonNull<NSEvent>| {
        let dragging = unsafe { event.as_ref() }.r#type() == NSEventType::LeftMouseDragged;
        if dragging != ANY_DRAG.get() {
            ANY_DRAG.set(dragging);
            crate::notch_event(Event::Dragging(dragging));
        }
    });
    let monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
        objc2_app_kit::NSEventMask::LeftMouseDragged | objc2_app_kit::NSEventMask::LeftMouseUp,
        &handler,
    );
    std::mem::forget(monitor);
}

/// A row's buttons carry the session (and request) they were drawn for in
/// their identifier, so a click means what was on screen when it landed.
fn mark(button: &NSButton, session: &str, request: Option<u64>) {
    let mark = match request {
        Some(request) => format!("{session}\u{1f}{request}"),
        None => session.to_string(),
    };
    let _: () = unsafe { msg_send![button, setIdentifier: &*NSString::from_str(&mark)] };
}

/// A double-click's second click. The first answered what was there, and
/// the next request may have moved up under the cursor since.
fn second_click() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    NSApplication::sharedApplication(mtm)
        .currentEvent()
        // Anything but a mouse event has no click count, and throws.
        .filter(|event| {
            matches!(
                event.r#type(),
                NSEventType::LeftMouseDown | NSEventType::LeftMouseUp
            )
        })
        .is_some_and(|event| event.clickCount() > 1)
}

/// The request a button was drawn for, to answer it.
fn answers_for(button: &NSButton) -> Option<(String, u64)> {
    let (session, request) = drawn_for(button)?;
    let request = request?;
    (!second_click()).then_some((session, request))
}

fn run_action(button: &NSButton, act: RunAct) {
    if let Some((session, _)) = drawn_for(button) {
        crate::notch_event(Event::Action(Action::Run(session, act)));
    }
}

fn drawn_for(button: &NSButton) -> Option<(String, Option<u64>)> {
    let mark: Option<Retained<NSString>> = unsafe { msg_send![button, identifier] };
    let mark = mark?.to_string();
    Some(match mark.split_once('\u{1f}') {
        Some((session, request)) => (session.to_string(), Some(request.parse().ok()?)),
        None => (mark, None),
    })
}

/// A number no earlier timer has seen, even one set by a notch or pill that
/// a display change has since replaced.
pub fn token() -> u64 {
    TOKENS.with(|tokens| {
        tokens.set(tokens.get() + 1);
        tokens.get()
    })
}

define_class!(
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PealPanel"]
    struct PealPanel;

    unsafe impl NSObjectProtocol for PealPanel {}

    impl PealPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            KEYABLE.get()
        }

        /// Escape while typing goes to the field editor, which hands it up
        /// the chain as this.
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            crate::notch_event(Event::Key(KEY_ESCAPE));
        }

        /// A click while the panel opens is held, and done once it has
        /// landed, on what was under the cursor as it looked then.
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            let opening = OPENING.get().is_some_and(|until| Instant::now() < until);
            if opening && event.r#type() == NSEventType::LeftMouseDown {
                // The second half of a double-click on the notch is not a
                // click on what grew under it.
                if event.clickCount() < 2 {
                    crate::notch_event(Event::HeldClick(event.locationInWindow()));
                }
                return;
            }
            let _: () = unsafe { msg_send![super(self), sendEvent: event] };
        }

        #[unsafe(method(resignKeyWindow))]
        fn resign_key_window(&self) {
            let _: () = unsafe { msg_send![super(self), resignKeyWindow] };
            crate::notch_event(Event::ResignedKey);
        }
    }
);

define_class!(
    /// The canvas: takes hover and clicks for the whole shape.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PealNotchView"]
    struct NotchView;

    unsafe impl NSObjectProtocol for NotchView {}

    impl NotchView {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            crate::notch_event(Event::Entered);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, _event: &NSEvent) {
            crate::notch_event(Event::Moved);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            crate::notch_event(Event::Exited);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            crate::notch_event(Event::Clicked);
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let code = event.keyCode();
            // A key held down moves the selection, but answers only once.
            if !event.isARepeat() || matches!(code, KEY_UP | KEY_DOWN) {
                crate::notch_event(Event::Key(code));
            }
        }

        // Peal is never the active app, so without this the first click
        // would only bring the window forward.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            // An item dragged off the shelf and back onto it is not a new one.
            if from_shelf(info) {
                return NSDragOperation::None;
            }
            crate::notch_event(Event::DragOver(true));
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            if from_shelf(info) {
                NSDragOperation::None
            } else {
                NSDragOperation::Copy
            }
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            crate::notch_event(Event::DragOver(false));
        }

        // A drop refused, or let go as the sliver resized under it, sends no
        // `draggingExited:`; without this the slot would stay.
        #[unsafe(method(draggingEnded:))]
        fn dragging_ended(&self, _info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            crate::notch_event(Event::DragOver(false));
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare_for_drag_operation(&self, _info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            true
        }

        // The pasteboard is only there until this returns, so it is read now.
        #[unsafe(method(performDragOperation:))]
        fn perform_drag_operation(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let dropped = take_drop(&info.draggingPasteboard());
            crate::notch_event(Event::Dropped(dropped));
            true
        }
    }
);

define_class!(
    /// A file on the shelf: dragged out, it goes where it's dropped. Its
    /// identifier is the item's ID, what can be done with it (`p` pinned,
    /// `t` may pin or unpin), and its path, split by U+001F.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PealShelfItem"]
    struct ShelfItem;

    unsafe impl NSObjectProtocol for ShelfItem {}

    unsafe impl NSDraggingSource for ShelfItem {
        // Copy only: allowed to move, Finder would take the file away from
        // where it was.
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn operations(
            &self,
            _session: &NSDraggingSession,
            _context: NSDraggingContext,
        ) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _session: &NSDraggingSession, _at: CGPoint, operation: NSDragOperation) {
            DRAGGING_OUT.set(false);
            if let Some((id, _, _)) = shelf_item(self) {
                crate::notch_event(Event::DraggedOut(id, operation != NSDragOperation::None));
            }
        }
    }

    impl ShelfItem {
        /// Taken here, so a click on an item isn't a click on the notch.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {}

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if !DRAGGING_OUT.get() {
                drag_out(self, event);
            }
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            show_on_hover(self, true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            show_on_hover(self, false);
        }

        #[unsafe(method(menuForEvent:))]
        fn menu_for_event(&self, _event: &NSEvent) -> *mut NSMenu {
            shelf_menu(self).map_or(std::ptr::null_mut(), Retained::autorelease_return)
        }

        #[unsafe(method(pinItem:))]
        fn pin_item(&self, _sender: Option<&AnyObject>) {
            if let Some((id, flags, _)) = shelf_item(self) {
                crate::notch_event(Event::Action(Action::ShelfPin(id, !flags.contains('p'))));
            }
        }

        #[unsafe(method(copyItem:))]
        fn copy_item(&self, _sender: Option<&AnyObject>) {
            if let Some((id, _, _)) = shelf_item(self) {
                crate::notch_event(Event::Action(Action::ShelfCopy(id)));
            }
        }

        #[unsafe(method(copyPath:))]
        fn copy_path(&self, _sender: Option<&AnyObject>) {
            if let Some((_, _, path)) = shelf_item(self) {
                let pasteboard = NSPasteboard::generalPasteboard();
                pasteboard.clearContents();
                pasteboard.setString_forType(&NSString::from_str(&path.to_string_lossy()), unsafe { NSPasteboardTypeString });
            }
        }

        #[unsafe(method(revealItem:))]
        fn reveal_item(&self, _sender: Option<&AnyObject>) {
            if let Some((id, _, _)) = shelf_item(self) {
                crate::notch_event(Event::Action(Action::ShelfReveal(id)));
            }
        }

        #[unsafe(method(removeItem:))]
        fn remove_item(&self, _sender: Option<&AnyObject>) {
            if let Some((id, _, _)) = shelf_item(self) {
                crate::notch_event(Event::Action(Action::ShelfRemove(id)));
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[name = "PealButton"]
    struct PealButton;

    unsafe impl NSObjectProtocol for PealButton {}

    impl PealButton {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.light(HOVER_FADE);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            if let Some(light) = self.lit() {
                light.removeFromSuperlayer();
            }
        }

        // As in a row: one drawn again under the pointer.
        #[unsafe(method(viewDidMoveToWindow))]
        fn did_move_to_window(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidMoveToWindow] };
            if under_pointer(self) {
                self.light(0.0);
            }
        }
    }
);

impl PealButton {
    fn lit(&self) -> Option<Retained<CALayer>> {
        let layers = unsafe { self.layer()?.sublayers() }?;
        layers
            .iter()
            .find(|layer| layer.name().is_some_and(|name| name.to_string() == "light"))
    }

    /// A tenth of its own text colour over a button with corners of its own:
    /// lighter on a dark fill, darker on a light one.
    fn light(&self, seconds: f64) {
        let (Some(layer), Some(tint)) = (self.layer(), self.contentTintColor()) else {
            return;
        };
        if layer.cornerRadius() == 0.0 || !self.isEnabled() || self.lit().is_some() {
            return;
        }
        let light = CALayer::new();
        light.setName(Some(ns_string!("light")));
        light.setFrame(self.bounds());
        light.setCornerRadius(layer.cornerRadius());
        light.setBackgroundColor(layer_color(&tint.colorWithAlphaComponent(0.1)).as_deref());
        if seconds > 0.0 {
            let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
            unsafe { fade.setFromValue(Some(NSNumber::new_f64(0.0).as_ref())) };
            fade.setDuration(seconds);
            light.addAnimation_forKey(&fade, Some(ns_string!("light")));
        }
        layer.addSublayer(&light);
    }
}

define_class!(
    /// A session row: a click anywhere outside its buttons opens the row, or
    /// the session when the row has nothing more to show. Its identifier is
    /// the session's ID.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PealRowView"]
    #[ivars = RowFills]
    struct PealRowView;

    unsafe impl NSObjectProtocol for PealRowView {}

    impl PealRowView {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            self.press();
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.hover(true, HOVER_FADE);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.hover(false, HOVER_FADE);
        }

        // A row drawn again under the pointer gets no mouseEntered.
        #[unsafe(method(viewDidMoveToWindow))]
        fn did_move_to_window(&self) {
            if under_pointer(self) {
                self.hover(true, 0.0);
            }
        }

        // A group VoiceOver reads as one sentence and enters for the
        // buttons inside; pressing it does what a click on the row does.
        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            true
        }

        #[unsafe(method(accessibilityRole))]
        fn accessibility_role(&self) -> *const NSString {
            ns_string!("AXGroup")
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn accessibility_perform_press(&self) -> bool {
            self.press();
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
    }
);

/// What a click lands on: a button by what it does and for what, or a row by
/// its session.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    Button(Option<Sel>, isize, Option<String>),
    Row(String),
}

/// A row's fill, and its fill under the pointer.
#[derive(Debug, Clone, Copy)]
struct RowFills {
    rest: Fill,
    hover: Fill,
}

impl RowFills {
    fn still(fill: Fill) -> Self {
        Self {
            rest: fill,
            hover: fill,
        }
    }
}

impl PealRowView {
    fn hover(&self, inside: bool, seconds: f64) {
        let fills = self.ivars();
        let Some(layer) = self.layer().filter(|_| fills.rest != fills.hover) else {
            return;
        };
        let fill = cg(if inside { fills.hover } else { fills.rest });
        if seconds > 0.0 {
            let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("backgroundColor")));
            let shown = unsafe { layer.presentationLayer() };
            let from = shown.as_ref().unwrap_or(&layer).backgroundColor();
            unsafe { fade.setFromValue(from.as_deref().map(AsRef::as_ref)) };
            fade.setDuration(seconds);
            layer.addAnimation_forKey(&fade, Some(ns_string!("hover")));
        }
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        layer.setBackgroundColor(Some(&fill));
        CATransaction::commit();
    }

    fn press(&self) {
        let id: Option<Retained<NSString>> = unsafe { msg_send![self, identifier] };
        if let Some(id) = id {
            crate::notch_event(Event::Action(Action::Row(id.to_string())));
        }
    }
}

define_class!(
    /// The target of every button in the panel.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PealNotchActions"]
    struct Actions;

    unsafe impl NSObjectProtocol for Actions {}

    impl Actions {
        #[unsafe(method(showSessions:))]
        fn show_sessions(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::ShowSessions));
        }
        #[unsafe(method(wakeDrawer:))]
        fn wake_drawer(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::WakeDrawer));
        }
        #[unsafe(method(showAll:))]
        fn show_all(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::ShowAll));
        }
        #[unsafe(method(showMusic:))]
        fn show_music(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::ShowMusic));
        }
        #[unsafe(method(close:))]
        fn close(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Close));
        }
        #[unsafe(method(openSession:))]
        fn open_session(&self, sender: &NSButton) {
            if let Some((session, _)) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::OpenSession(session)));
            }
        }
        #[unsafe(method(allow:))]
        fn allow(&self, sender: &NSButton) {
            if let Some((session, request)) = answers_for(sender) {
                crate::notch_event(Event::Action(Action::Allow(session, request)));
            }
        }
        #[unsafe(method(allowAll:))]
        fn allow_all(&self, sender: &NSButton) {
            let mark: Option<Retained<NSString>> = unsafe { msg_send![sender, identifier] };
            let Some(mark) = mark.filter(|_| !second_click()) else {
                return;
            };
            let members = mark
                .to_string()
                .split('\u{1e}')
                .filter_map(|member| {
                    let (session, request) = member.split_once('\u{1f}')?;
                    Some((session.to_string(), request.parse().ok()?))
                })
                .collect();
            crate::notch_event(Event::Action(Action::AllowAll(members)));
        }
        #[unsafe(method(usageMenu:))]
        fn usage_menu(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::UsageMenu));
        }
        #[unsafe(method(allowAlways:))]
        fn allow_always(&self, sender: &NSButton) {
            if let Some((session, request)) = answers_for(sender) {
                crate::notch_event(Event::Action(Action::AllowAlways(session, request)));
            }
        }
        #[unsafe(method(answerQuestion:))]
        fn answer_question(&self, sender: &NSButton) {
            if let Some((session, request)) = answers_for(sender) {
                let option = sender.tag().max(0) as usize;
                crate::notch_event(Event::Action(Action::AnswerQuestion(session, request, option)));
            }
        }
        #[unsafe(method(questionNext:))]
        fn question_next(&self, sender: &NSButton) {
            if let Some((session, Some(request))) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::QuestionNext(session, request)));
            }
        }
        #[unsafe(method(questionBack:))]
        fn question_back(&self, sender: &NSButton) {
            if let Some((session, Some(request))) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::QuestionBack(session, request)));
            }
        }
        #[unsafe(method(approveAcceptEdits:))]
        fn approve_accept_edits(&self, sender: &NSButton) {
            if let Some((session, request)) = answers_for(sender) {
                crate::notch_event(Event::Action(Action::ApproveAcceptEdits(session, request)));
            }
        }
        #[unsafe(method(keepPlanning:))]
        fn keep_planning(&self, sender: &NSButton) {
            if let Some((session, request)) = answers_for(sender) {
                crate::notch_event(Event::Action(Action::KeepPlanning(session, request)));
            }
        }
        #[unsafe(method(deny:))]
        fn deny(&self, sender: &NSButton) {
            if let Some((session, request)) = answers_for(sender) {
                crate::notch_event(Event::Action(Action::Deny(session, request)));
            }
        }
        #[unsafe(method(playPause:))]
        fn play_pause(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::PlayPause));
        }
        #[unsafe(method(nextTrack:))]
        fn next_track(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Next));
        }
        #[unsafe(method(previousTrack:))]
        fn previous_track(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Previous));
        }
        #[unsafe(method(openSpotify:))]
        fn open_spotify(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::OpenSpotify));
        }
        #[unsafe(method(showNew:))]
        fn show_new(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::ShowNew));
        }
        #[unsafe(method(showShelf:))]
        fn show_shelf(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::ShowShelf));
        }
        #[unsafe(method(wakeMe:))]
        fn wake_me(&self, sender: &NSButton) {
            if let Some((session, _)) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::Wake(session)));
            }
        }
        #[unsafe(method(stopWake:))]
        fn stop_wake(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::StopWake));
        }
        #[unsafe(method(pickSlowAfter:))]
        fn pick_slow_after(&self, sender: &NSSegmentedControl) {
            crate::notch_event(Event::Action(Action::SlowAfter(sender.selectedSegment().max(0) as usize)));
        }
        #[unsafe(method(editIgnore:))]
        fn edit_ignore(&self, sender: &NSTextField) {
            crate::notch_event(Event::Action(Action::Ignore(sender.stringValue().to_string())));
        }
        #[unsafe(method(dispatchProject:))]
        fn dispatch_project(&self, sender: &NSButton) {
            if let Some(index) = drawn_for(sender).and_then(|(index, _)| index.parse().ok()) {
                crate::notch_event(Event::Action(Action::DispatchProject(index)));
            }
        }
        #[unsafe(method(dispatchMode:))]
        fn dispatch_mode(&self, sender: &NSButton) {
            if let Some(mode) = drawn_for(sender).and_then(|(index, _)| index.parse().ok()) {
                crate::notch_event(Event::Action(Action::DispatchMode(mode)));
            }
        }
        #[unsafe(method(dispatchWorktree:))]
        fn dispatch_worktree(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::DispatchWorktree));
        }
        #[unsafe(method(runStop:))]
        fn run_stop(&self, sender: &NSButton) {
            run_action(sender, RunAct::Stop);
        }
        #[unsafe(method(runTerminal:))]
        fn run_terminal(&self, sender: &NSButton) {
            run_action(sender, RunAct::Terminal);
        }
        #[unsafe(method(runVsCode:))]
        fn run_vscode(&self, sender: &NSButton) {
            run_action(sender, RunAct::VsCode);
        }
        #[unsafe(method(runReveal:))]
        fn run_reveal(&self, sender: &NSButton) {
            run_action(sender, RunAct::Reveal);
        }
        #[unsafe(method(dispatchStart:))]
        fn dispatch_start(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::DispatchStart));
        }
        #[unsafe(method(awakeMenu:))]
        fn awake_menu(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::AwakeMenu));
        }
        #[unsafe(method(keepAwake:))]
        fn keep_awake(&self, sender: &NSButton) {
            if let Some((choice, _)) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::KeepAwake(choice)));
            }
        }
        #[unsafe(method(showSettings:))]
        fn show_settings(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Settings));
        }
        #[unsafe(method(doneSettings:))]
        fn done_settings(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::ShowSessions));
        }
        #[unsafe(method(toggle:))]
        fn toggle(&self, sender: &NSSwitch) {
            let on = sender.state() == NSControlStateValueOn;
            // The source tiles dim while off; done here, on the sender, so
            // the switch isn't rebuilt under the click.
            let tag = sender.tag().max(0) as usize;
            if tag < 3
                && let Some(tile) = unsafe { sender.superview() }
            {
                let (from, to) = if on { (0.5, 1.0) } else { (1.0, 0.5) };
                if let Some(layer) = tile.layer() {
                    layer.addAnimation_forKey(&fade(from, to, 0.0, 0.2), Some(ns_string!("fade")));
                }
                tile.setAlphaValue(to.into());
            }
            crate::notch_event(Event::Action(Action::Toggle(tag, on)));
        }
        #[unsafe(method(pickOpenOn:))]
        fn pick_open_on(&self, sender: &NSSegmentedControl) {
            crate::notch_event(Event::Action(Action::OpenOn(sender.selectedSegment().max(0) as usize)));
        }
        #[unsafe(method(pickTheme:))]
        fn pick_theme(&self, sender: &NSPopUpButton) {
            crate::notch_event(Event::Action(Action::Theme(sender.indexOfSelectedItem().max(0) as usize)));
        }
        #[unsafe(method(pickAccent:))]
        fn pick_accent(&self, sender: &NSSegmentedControl) {
            crate::notch_event(Event::Action(Action::Accent(sender.selectedSegment().max(0) as usize)));
        }
        #[unsafe(method(pickSettingsPage:))]
        fn pick_settings_page(&self, sender: &NSControl) {
            crate::notch_event(Event::Action(Action::SettingsPage(sender.tag().max(0) as usize)));
        }
        #[unsafe(method(addShell:))]
        fn add_shell(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Shell(true)));
        }
        #[unsafe(method(removeShell:))]
        fn remove_shell(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Shell(false)));
        }
        #[unsafe(method(pickGuard:))]
        fn pick_guard(&self, sender: &NSSegmentedControl) {
            crate::notch_event(Event::Action(Action::Guard(
                sender.tag().max(0) as usize,
                sender.selectedSegment().max(0) as usize,
            )));
        }
        #[unsafe(method(pickAlert:))]
        fn pick_alert(&self, sender: &NSSegmentedControl) {
            let picked = (0..sender.segmentCount())
                .filter(|i| sender.isSelectedForSegment(*i))
                .map(|i| i as usize)
                .collect();
            crate::notch_event(Event::Action(Action::Alert(sender.tag().max(0) as usize, picked)));
        }
        #[unsafe(method(pickNoNotch:))]
        fn pick_no_notch(&self, sender: &NSSegmentedControl) {
            crate::notch_event(Event::Action(Action::NoNotch(sender.selectedSegment().max(0) as usize)));
        }
        #[unsafe(method(pickSound:))]
        fn pick_sound(&self, sender: &NSPopUpButton) {
            let item = sender.indexOfSelectedItem().max(0) as usize;
            crate::notch_event(Event::Action(Action::RuleSound(sender.tag().max(0) as usize, item)));
        }
        #[unsafe(method(pickRuleShow:))]
        fn pick_rule_show(&self, sender: &NSSegmentedControl) {
            crate::notch_event(Event::Action(Action::RuleShow(
                sender.tag().max(0) as usize,
                sender.selectedSegment().max(0) as usize,
            )));
        }
        #[unsafe(method(pickRuleSeconds:))]
        fn pick_rule_seconds(&self, sender: &NSPopUpButton) {
            crate::notch_event(Event::Action(Action::RuleSeconds(
                sender.tag().max(0) as usize,
                sender.indexOfSelectedItem().max(0) as usize,
            )));
        }
        #[unsafe(method(toggleThrough:))]
        fn toggle_through(&self, sender: &NSButton) {
            crate::notch_event(Event::Action(Action::RuleThrough(
                sender.tag().max(0) as usize,
                sender.state() == NSControlStateValueOn,
            )));
        }
        #[unsafe(method(pickQuietFrom:))]
        fn pick_quiet_from(&self, sender: &NSPopUpButton) {
            crate::notch_event(Event::Action(Action::QuietFrom(sender.indexOfSelectedItem().max(0) as usize)));
        }
        #[unsafe(method(pickQuietTo:))]
        fn pick_quiet_to(&self, sender: &NSPopUpButton) {
            crate::notch_event(Event::Action(Action::QuietTo(sender.indexOfSelectedItem().max(0) as usize)));
        }
        #[unsafe(method(revealConfig:))]
        fn reveal_config(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Reveal));
        }

        #[unsafe(method(revealLog:))]
        fn reveal_log(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::RevealLog));
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Quit));
        }

        #[unsafe(method(update:))]
        fn update(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Update));
        }

        #[unsafe(method(releaseNotes:))]
        fn release_notes(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::ReleaseNotes));
        }
        #[unsafe(method(checkUpdate:))]
        fn check_update(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::CheckUpdate));
        }
    }
);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Closed,
    Arrival,
    /// A request, down with its answers.
    Asking,
    Open(Tab),
    Settings,
}

/// The visible black body, centred under the notch: everything but the ears.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Body {
    width: CGFloat,
    height: CGFloat,
    radius: CGFloat,
}

#[derive(Clone, Copy)]
enum Weight {
    Regular,
    Semibold,
    Bold,
}

/// The right wing's status: a mark and a count per state, and the word
/// when one state is live and it fits.
struct StatusLayers {
    dot: Retained<CALayer>,
    /// Pulses out from the waiting dot.
    halo: Retained<CALayer>,
    /// The working mark: a faint track with an arc that turns.
    ring: Retained<CALayer>,
    arc: Retained<CAShapeLayer>,
    check: Retained<CAShapeLayer>,
    count: Retained<CATextLayer>,
    /// The working count, beside a waiting one.
    second: Retained<CATextLayer>,
    word: Retained<CATextLayer>,
    /// The left wing's shelf count, beside the tray.
    held: Retained<CATextLayer>,
}

impl StatusLayers {
    /// Everything but the arc, which turns inside the ring.
    fn all(&self) -> [&CALayer; 7] {
        [
            &self.dot,
            &self.halo,
            &self.ring,
            &self.check,
            &self.count,
            &self.second,
            &self.word,
        ]
    }
}

/// The glass behind an open panel, and the mask that cuts the black shape
/// back to the camera's row while it shows.
struct Backdrop {
    view: Retained<NSView>,
    mask: Retained<CALayer>,
    /// The black below the camera line, in the mask: faded out under the glass.
    below: Retained<CALayer>,
    on: bool,
    /// Bumped on every change, so a fade-out that finishes after the panel
    /// has opened again leaves the glass in place.
    generation: Rc<Cell<u64>>,
}

pub struct Notch {
    mtm: MainThreadMarker,
    panel: Retained<PealPanel>,
    canvas: Retained<NotchView>,
    /// Holds the content, masked to the shape so nothing shows outside the
    /// black while it grows or shrinks.
    clip: Retained<NSView>,
    clip_mask: Retained<CAShapeLayer>,
    content: Option<(Retained<NSView>, Mode)>,
    /// Liquid Glass behind an open panel, in the Glass theme.
    backdrop: Option<Backdrop>,
    actions: Retained<Actions>,
    shape: Retained<CAShapeLayer>,
    icon: Retained<CALayer>,
    /// Behind the icon: rings out once when a subagent finishes.
    ripple: Retained<CALayer>,
    status: StatusLayers,
    bars: Vec<Retained<CALayer>>,
    /// The wings' outer edges and shared centre line, in canvas coordinates.
    left_edge: CGFloat,
    right_edge: CGFloat,
    mid_y: CGFloat,
    /// What the right wing showed last, so a count that changes can roll.
    right: Option<Right>,
    palette: Palette,
    claude_glyph: Option<Retained<NSImage>>,
    default_glyph: Option<Retained<NSImage>>,
    glyphs: Glyphs,
    top_center: CGPoint,
    notch_width: CGFloat,
    height: CGFloat,
    mode: Mode,
    model: NotchModel,
    panel_model: PanelModel,
    /// When that was: a playing track has moved on since.
    modelled: Instant,
    shown: Option<PanelView>,
    body: Body,
    inside: bool,
    hover: u64,
    /// When something in the panel was last clicked: what it changes can
    /// shrink the panel out from under a cursor that hasn't moved.
    acted: Option<Instant>,
    arrival: u64,
    /// When the arrival folds, and since when hovering has held it down.
    arrival_due: Instant,
    arrival_held: Option<Instant>,
    /// Where a click on the arrival takes you.
    arrival_target: Option<Activate>,
    /// The session whose question is dropping down, while its request is
    /// still on its way.
    arrival_ask: Option<String>,
    /// The sessions whose requests dropped down, oldest first.
    asks: Vec<String>,
    /// What `Mode::Asking` drew last.
    asked: Option<Asked>,
    asked_at: Instant,
    countdown: Option<Retained<CALayer>>,
    /// Bumped on every transition, so a collapse that finishes after the
    /// notch has grown again doesn't shrink or hide it.
    generation: Rc<Cell<u64>>,
    elapsed: Option<(Retained<NSTextField>, Duration, Instant)>,
    /// The Claude tab's rows as last drawn.
    drawn_rows: Drawn,
    tick: u64,
    /// The keyboard's session, and the request it had when selected,
    /// while the shortcut has the panel open. A new request in that session
    /// isn't selected until you move to it.
    selected: Option<(String, Option<u64>)>,
    /// The New session tab's form, kept while the panel redraws and closes.
    compose: Compose,
    /// The view whose hint is pending or showing, and its timer's token.
    hinted: Option<(usize, u64)>,
    bubble: Option<Retained<NSView>>,
    /// What shows in the slot under the tabs: usage, keep awake, wake me
    /// or the New session form.
    drawer: Option<Drawer>,
    /// "+N more" was opened: every working and finished row shows.
    all: bool,
    /// Keep awake, seen with the panel closed: a line on the right wing's
    /// bottom edge, or in a lip under an idle notch.
    awake_line: Retained<CALayer>,
    /// Rows whose request is too long to show whole: Allow isn't offered,
    /// since it would approve what you can't read.
    too_long: Vec<String>,
    /// The commands that scroll, by row and request, so a rebuild while
    /// you read one keeps your place.
    scrolled: Scrolled,
    /// What has been picked so far on a request of questions, by row and
    /// request: the panel is rebuilt between picks.
    answering: Vec<(String, Answering)>,
    /// Whether the panel has the keyboard: opened by the shortcut, or showing
    /// settings, whose popups and switches want a key window.
    keyboard: bool,
    config: Config,
    /// Which settings page shows: 0 is General, 1 is Guard.
    settings_page: usize,
    /// A newer release, and whether it is being installed.
    update: Option<(String, bool)>,
    /// Why the last try to install it stopped.
    update_failed: Option<String>,
    /// A check for a newer release is on its way.
    checking: bool,
    /// The session whose row is open on its trail and plan.
    expanded: Option<String>,
    /// A click made while the panel opened: where it was aimed, in the clip's
    /// coordinates once laid out, and what was there.
    held_click: Option<(CGPoint, Target)>,
    shelf: Shelf,
    /// Something the shelf could hold is being dragged over the notch.
    drop_hover: bool,
    /// The items the sliver was drawn with, and whether it had a drop slot,
    /// so a redraw of the wings leaves it alone.
    sliver_drawn: Option<(Vec<u64>, bool)>,
    /// The closed notch shows its wings, so redrawing it doesn't bring them
    /// in again.
    wings_shown: bool,
    /// Each item's picture, read once.
    thumbs: RefCell<HashMap<u64, Retained<NSImage>>>,
}

impl Notch {
    /// `None` on Macs without a notch: phase 7 adds the pill for those.
    pub fn new(mtm: MainThreadMarker, resources: Option<&Path>) -> Option<Self> {
        let screen = NSScreen::screens(mtm)
            .iter()
            .find(|s| s.safeAreaInsets().top > 0.0)?;
        let frame = screen.frame();
        let height = screen.safeAreaInsets().top;
        let notch_width = frame.size.width
            - screen.auxiliaryTopLeftArea().size.width
            - screen.auxiliaryTopRightArea().size.width;
        let scale = screen.backingScaleFactor();
        peal_proto::log!(
            "notch {notch_width}×{height} pt on a {}×{} screen",
            frame.size.width,
            frame.size.height
        );
        let top_center = CGPoint::new(
            frame.origin.x + frame.size.width / 2.0,
            frame.origin.y + frame.size.height,
        );

        let panel: Retained<PealPanel> = unsafe {
            msg_send![
                PealPanel::alloc(mtm),
                initWithContentRect: rect(top_center.x, top_center.y - height, notch_width, height),
                styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        };
        overlay(&panel);
        panel.setAcceptsMouseMovedEvents(true);
        let dark = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua });
        panel.setAppearance(dark.as_deref());

        let canvas: Retained<NotchView> = unsafe {
            msg_send![
                NotchView::alloc(mtm),
                initWithFrame: rect(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT)
            ]
        };
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                CGRect::ZERO,
                NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&canvas),
                None,
            )
        };
        canvas.addTrackingArea(&tracking);
        canvas.registerForDraggedTypes(&droppable());
        panel.contentView()?.addSubview(&canvas);

        // Shape and wings live in a layer-hosting view of their own, beneath
        // the panel's real controls.
        let shapes = NSView::initWithFrame(
            NSView::alloc(mtm),
            rect(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
        );
        let root = CALayer::new();
        shapes.setLayer(Some(&root));
        shapes.setWantsLayer(true);
        canvas.addSubview(&shapes);

        let shape = CAShapeLayer::new();
        shape.setFrame(rect(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
        shape.setFillColor(Some(&rgb(0x000000)));
        shape.setOpacity(0.0);
        root.addSublayer(&shape);

        let clip = NSView::initWithFrame(
            NSView::alloc(mtm),
            rect(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
        );
        clip.setWantsLayer(true);
        canvas.addSubview(&clip);
        let clip_mask = CAShapeLayer::new();
        clip_mask.setFrame(rect(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
        unsafe { clip.layer()?.setMask(Some(&clip_mask)) };

        let mid_y = CANVAS_HEIGHT - height / 2.0;
        let left_edge = CANVAS_WIDTH / 2.0 - notch_width / 2.0 - WING;
        let right_edge = CANVAS_WIDTH / 2.0 + notch_width / 2.0 + WING;

        let icon_frame = rect(left_edge + INSET, mid_y - ICON / 2.0, ICON, ICON);
        // Just outside the icon, so it shows from its first frame rather
        // than only once it has grown out from under it.
        let ripple = CALayer::new();
        ripple.setFrame(rect(
            icon_frame.origin.x - RIPPLE_GAP,
            icon_frame.origin.y - RIPPLE_GAP,
            ICON + 2.0 * RIPPLE_GAP,
            ICON + 2.0 * RIPPLE_GAP,
        ));
        ripple.setCornerRadius(5.0 + RIPPLE_GAP);
        ripple.setBorderWidth(1.5);
        ripple.setOpacity(0.0);
        root.addSublayer(&ripple);

        let icon = CALayer::new();
        icon.setFrame(icon_frame);
        icon.setCornerRadius(5.0);
        icon.setMasksToBounds(true);
        icon.setContentsGravity(unsafe { kCAGravityResizeAspectFill });
        icon.setContentsScale(scale);
        root.addSublayer(&icon);

        let status = status_layers(&root, scale);

        // Keep awake, on the closed notch: along the right wing's bottom
        // edge, or in a lip under an idle notch. Never inside the notch's
        // outline, which the camera housing covers.
        let awake_line = CALayer::new();
        awake_line.setCornerRadius(0.75);
        awake_line.setOpacity(0.0);
        root.addSublayer(&awake_line);

        let bars = (0..4)
            .map(|_| {
                let bar = CALayer::new();
                // Grow from the bottom edge.
                bar.setAnchorPoint(CGPoint::new(0.5, 0.0));
                bar.setCornerRadius(BAR_WIDTH / 2.0);
                root.addSublayer(&bar);
                bar
            })
            .collect();

        let actions: Retained<Actions> = unsafe { msg_send![Actions::alloc(mtm), init] };
        let glyph = |name: &str| resources.and_then(|dir| image(&dir.join("Glyphs").join(name)));
        let body = Body {
            width: notch_width,
            height,
            radius: 8.0,
        };
        let mut notch = Self {
            mtm,
            panel,
            canvas,
            clip,
            clip_mask,
            content: None,
            backdrop: None,
            actions,
            shape,
            icon,
            ripple,
            status,
            bars,
            left_edge,
            right_edge,
            mid_y,
            right: None,
            palette: theme::palette(Default::default(), has_glass()),
            claude_glyph: glyph("claude.png"),
            default_glyph: glyph("default.png"),
            glyphs: Glyphs::load(resources),
            top_center,
            notch_width,
            height,
            mode: Mode::Closed,
            model: NotchModel::Idle,
            panel_model: PanelModel::default(),
            modelled: Instant::now(),
            shown: None,
            body,
            inside: false,
            hover: 0,
            acted: None,
            arrival: 0,
            arrival_due: Instant::now(),
            arrival_held: None,
            arrival_target: None,
            arrival_ask: None,
            asks: Vec::new(),
            asked: None,
            asked_at: Instant::now(),
            countdown: None,
            generation: Rc::default(),
            elapsed: None,
            drawn_rows: Vec::new(),
            tick: 0,
            selected: None,
            too_long: Vec::new(),
            scrolled: Vec::new(),
            answering: Vec::new(),
            drawer: None,
            all: false,
            hinted: None,
            bubble: None,
            awake_line,
            compose: Compose::default(),
            keyboard: false,
            config: Config::default(),
            settings_page: 0,
            checking: false,
            update: None,
            update_failed: None,
            expanded: None,
            held_click: None,
            shelf: Shelf::load(),
            drop_hover: false,
            sliver_drawn: None,
            wings_shown: false,
            thumbs: RefCell::default(),
        };
        let path = notch.path(body);
        notch.shape.setPath(Some(&path));
        notch.clip_mask.setPath(Some(&path));
        notch.show_wings(false);
        notch.place_window(body);
        // Items left in transit when Peal last quit are still there.
        if notch.shelf.transit().next().is_some() {
            notch.show_closed();
        }
        notch.panel.setIgnoresMouseEvents(notch.ignores_mouse(true));
        notch.panel.orderFrontRegardless();
        crate::space::pin(&notch.panel);
        Some(notch)
    }

    /// Whether what's showing counts minutes, and so needs a redraw now and
    /// then with no news.
    pub fn shows_ages(&self) -> bool {
        self.is_open() || self.mode == Mode::Asking
    }

    pub fn is_open(&self) -> bool {
        matches!(self.mode, Mode::Open(_) | Mode::Settings)
    }

    /// The settings changed. The panel's own edits are already in `config`,
    /// so only an edit to the file rebuilds the settings under the cursor.
    pub fn configure(&mut self, config: &Config) {
        if *config == self.config {
            return;
        }
        self.config = config.clone();
        self.shelf.set_limits(config.shelf);
        if self.mode == Mode::Closed && self.is_idle(self.body) {
            self.panel.setIgnoresMouseEvents(self.ignores_mouse(true));
        }
        self.restyle();
        if self.mode == Mode::Settings {
            self.show_settings();
        }
    }

    /// A newer release turned up.
    /// A check that was asked for is done, whatever it found.
    pub fn update_checked(&mut self) {
        self.checking = false;
        if self.mode == Mode::Settings {
            self.show_settings();
        }
    }

    pub fn offer_update(&mut self, version: String) {
        self.checking = false;
        if self
            .update
            .as_ref()
            .is_some_and(|(seen, _)| *seen == version)
        {
            return;
        }
        self.update = Some((version, false));
        self.update_failed = None;
        if self.mode == Mode::Settings {
            self.show_settings();
        }
    }

    /// The update stopped short and this Peal is still the one running: the
    /// button comes back, with why.
    pub fn update_failed(&mut self, reason: String) {
        let Some((_, installing)) = &mut self.update else {
            return;
        };
        *installing = false;
        self.update_failed = Some(reason);
        if self.mode == Mode::Settings {
            self.show_settings();
        }
    }

    /// The store changed: keep the latest, and redraw whatever is showing.
    pub fn render(&mut self, model: &NotchModel, panel: &PanelModel) {
        let awake_before = self.panel_model.awake.clone();
        // Wake me opens its drawer as it starts; once it ends, the drawer
        // has nothing to say.
        match (&self.panel_model.wake, &panel.wake) {
            (None, Some(_)) if self.drawer != Some(Drawer::New) => {
                self.drawer = Some(Drawer::Wake);
            }
            (Some(_), None) if self.drawer == Some(Drawer::Wake) => self.drawer = None,
            _ => {}
        }
        self.panel_model = panel.clone();
        self.modelled = Instant::now();
        let model_changed = *model != self.model || awake_before.is_some() != panel.awake.is_some();
        self.model = model.clone();
        match self.mode {
            Mode::Closed if model_changed => self.show_closed(),
            Mode::Open(tab) => self.show_open(tab, false),
            Mode::Asking => self.show_ask(false),
            Mode::Arrival => {
                if let Some(id) = self.arrival_ask.clone() {
                    self.ask(id);
                }
            }
            _ => {}
        }
        if self.panel_model.awake != awake_before {
            self.show_awake_line();
        }
    }

    pub fn handle(&mut self, event: Event) -> Option<Effect> {
        match event {
            // Entering alone doesn't open: the window also "enters" a cursor
            // that's sitting still when it grows underneath it. Only the
            // mouse actually moving over the black shape opens the panel.
            Event::Entered => {
                self.inside = true;
                self.hover = token();
                if self.mode == Mode::Closed && self.shelf.transit().next().is_some() {
                    self.show_closed();
                }
            }
            Event::Hint(token) => self.show_hint(token),
            Event::Moved => {
                self.hover_hint();
                if self.config.notch.open_on == OpenOn::Hover && self.can_open() {
                    self.open(None);
                } else if self.is_down() {
                    self.hold_arrival();
                }
            }
            Event::Exited => {
                self.hide_hint();
                self.inside = false;
                self.hover = token();
                let hover = self.hover;
                // Just after a click the panel may have shrunk away from a
                // still cursor: give the change a moment to be seen.
                let delay = if self
                    .acted
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
                {
                    SHRUNK_CLOSE_DELAY
                } else {
                    CLOSE_DELAY
                };
                self.after(delay, Event::CloseIfOutside(hover));
                self.release_arrival();
            }
            Event::Clicked => {
                if self.mode == Mode::Arrival
                    && let Some(target) = self.arrival_target.take()
                {
                    self.mode = Mode::Closed;
                    self.show_closed();
                    return Some(Effect::Activate(target));
                }
                if self.config.notch.open_on != OpenOn::Shortcut
                    && !self.is_open()
                    && self.over_wings()
                {
                    self.open(None);
                }
            }
            Event::Shortcut => {
                if self.keyboard {
                    self.close();
                } else {
                    self.open_for_keyboard();
                }
            }
            Event::NewSession => self.open_new(),
            Event::Key(code) => return self.key(code),
            // You clicked into another app: it has the keyboard again. Told a
            // turn later, by when the panel may have taken it back.
            Event::ResignedKey => {
                if self.keyboard && !self.panel.isKeyWindow() {
                    self.close();
                }
            }
            // Settings stay until Done, Escape or a click elsewhere: a popup's
            // menu takes the cursor outside the notch.
            Event::CloseIfOutside(hover) => {
                if hover == self.hover
                    && !self.inside
                    && !DRAGGING_OUT.get()
                    && self.is_open()
                    && self.mode != Mode::Settings
                    && !self.composing()
                {
                    self.close();
                } else if hover == self.hover
                    && !self.inside
                    && self.mode == Mode::Closed
                    && self.sliver_drawn.is_some()
                {
                    // The sliver folds once the cursor has left it.
                    self.show_closed();
                }
            }
            Event::ArrivalDone(arrival) => {
                if arrival != self.arrival || self.arrival_held.is_some() {
                    return None;
                }
                if self.mode == Mode::Asking && !self.asks.is_empty() {
                    // It still waits, in the panel and in its session.
                    let id = self.asks.remove(0);
                    peal_proto::log!("request folded unanswered, session {}", crate::short(&id));
                    self.show_ask(false);
                } else if self.mode == Mode::Arrival {
                    self.mode = Mode::Closed;
                    self.show_closed();
                }
            }
            Event::Tick(tick) => self.update_elapsed(tick),
            Event::Action(action) => return self.act(action),
            Event::HeldClick(point) => self.hold_click(point),
            Event::DragOver(over) => self.drag_over(over),
            Event::Wake => return self.wake_key(),
            Event::Dragging(true) => {
                if self.mode == Mode::Closed {
                    self.panel.setIgnoresMouseEvents(false);
                }
            }
            Event::Dragging(false) => self.after(Duration::from_millis(500), Event::DragSettled),
            Event::DragSettled => {
                if self.mode == Mode::Closed && !ANY_DRAG.get() {
                    self.panel
                        .setIgnoresMouseEvents(self.ignores_mouse(self.is_idle(self.body)));
                }
            }
            Event::Dropped(files) => self.dropped(files),
            Event::DraggedOut(id, landed) => {
                if landed {
                    self.shelf.used(id);
                    self.shelf.save();
                }
                self.shelf.sweep();
                self.shelf_changed();
                // Dropped somewhere else: the panel it came from has done
                // its job.
                if self.is_open() && !self.mouse_in_window() {
                    self.inside = false;
                    self.close();
                }
            }
        }
        None
    }

    /// ⌃⌥W stops wake me, or starts it on the session the keyboard is on,
    /// or on the only one working. With several working and none picked,
    /// the panel opens for you to pick one with its moon.
    fn wake_key(&mut self) -> Option<Effect> {
        if self.panel_model.wake.is_some() {
            return Some(Effect::Wake(None));
        }
        let working: Vec<String> = self
            .panel_model
            .sessions
            .iter()
            .filter(|s| s.mid_turn)
            .map(|s| s.id.clone())
            .collect();
        let pick = self
            .selection()
            .filter(|id| working.contains(id))
            .or_else(|| (working.len() == 1).then(|| working[0].clone()));
        if pick.is_none() && !working.is_empty() {
            self.drawer = Some(Drawer::Wake);
            self.open_for_keyboard();
        }
        pick.map(|id| Effect::Wake(Some(id)))
    }

    /// Over the closed notch, a drag brings down the sliver with a slot for
    /// it; over the open panel, the Shelf tab.
    fn drag_over(&mut self, over: bool) {
        if over == self.drop_hover {
            return;
        }
        self.drop_hover = over;
        match self.mode {
            Mode::Closed => self.show_closed(),
            Mode::Open(Tab::Shelf) => self.show_open(Tab::Shelf, true),
            Mode::Open(_) if over => self.open(Some(Tab::Shelf)),
            _ => {}
        }
        // A drag sends no mouse events: once it has left, the panel closes
        // as if the cursor had just gone.
        if !over && self.is_open() && !self.mouse_in_window() {
            self.inside = false;
            self.hover = token();
            let hover = self.hover;
            self.after(CLOSE_DELAY, Event::CloseIfOutside(hover));
        }
    }

    fn dropped(&mut self, files: Vec<(PathBuf, bool)>) {
        self.drop_hover = false;
        let mut added = false;
        for (path, kept) in files {
            let (path, kept) = if kept {
                (path, true)
            } else {
                shelf::hold_temporary(path)
            };
            added |= self.shelf.add(path, kept);
        }
        if added {
            self.shelf.save();
        } else if self.shelf.has_room() {
            // Promised files are still on their way, or nothing came.
        } else {
            objc2_app_kit::NSBeep();
        }
        self.shelf_changed();
    }

    /// Redraws what shows the shelf.
    fn shelf_changed(&mut self) {
        self.drop_thumbs();
        match self.mode {
            Mode::Closed => self.show_closed(),
            Mode::Open(Tab::Shelf) => self.show_open(Tab::Shelf, true),
            _ => {}
        }
    }

    fn mouse_in_window(&self) -> bool {
        let mouse = NSEvent::mouseLocation();
        let frame = self.panel.frame();
        mouse.x >= frame.origin.x
            && mouse.x <= frame.origin.x + frame.size.width
            && mouse.y >= frame.origin.y
            && mouse.y <= frame.origin.y + frame.size.height
    }

    /// The content springs up from smaller about the notch, so the view
    /// under the cursor now is not the one drawn there. The click is taken
    /// back through the scale it was drawn at, to where that view sits once
    /// the panel lands.
    fn hold_click(&mut self, point: CGPoint) {
        let Some(layer) = self.content.as_ref().and_then(|(view, _)| view.layer()) else {
            return;
        };
        // SAFETY: read on the main thread, for this one turn.
        let drawn = unsafe { layer.presentationLayer() }.unwrap_or(layer);
        let t = drawn.transform();
        let seen = self.clip.convertPoint_fromView(point, None);
        // About the layer's position, as Core Animation applies it.
        let at = drawn.position();
        let scale = |m: CGFloat| if m.abs() < 0.01 { 1.0 } else { m };
        let point = CGPoint::new(
            at.x + (seen.x - at.x - t.m41) / scale(t.m11),
            at.y + (seen.y - at.y - t.m42) / scale(t.m22),
        );
        self.held_click = self.target_at(point).map(|(_, target)| (point, target));
    }

    /// The held click, done once the panel has landed, if what it was on is
    /// still there: a request can come in or be answered meanwhile.
    fn release_click(&mut self) {
        let Some((point, held)) = self.held_click.take().filter(|_| self.is_open()) else {
            return;
        };
        let Some((view, target)) = self.target_at(point).filter(|(_, now)| *now == held) else {
            return;
        };
        match target {
            Target::Button(..) => {
                let _: () = unsafe { msg_send![&*view, performClick: None::<&AnyObject>] };
            }
            Target::Row(id) => crate::notch_event(Event::Action(Action::Row(id))),
        }
    }

    /// The button or row at a point of the panel.
    fn target_at(&self, point: CGPoint) -> Option<(Retained<NSView>, Target)> {
        let mut view = self.content.as_ref()?.0.hitTest(point)?;
        loop {
            let id = || {
                let id: Option<Retained<NSString>> = unsafe { msg_send![&*view, identifier] };
                id.map(|id| id.to_string())
            };
            if let Some(button) = view.downcast_ref::<NSButton>() {
                let target = Target::Button(button.action(), button.tag(), id());
                return Some((view, target));
            }
            if view.isKindOfClass(PealRowView::class()) {
                let target = Target::Row(id()?);
                return Some((view, target));
            }
            view = unsafe { view.superview() }?;
        }
    }

    /// A new event drops down for a few seconds, then folds into its wing.
    /// With the panel open, the new row is already there. The caller plays
    /// the sound, once for the notch and every pill.
    ///
    /// A request the notch can answer drops down with its answers instead,
    /// for longer; other news leaves it be.
    pub fn arrive(&mut self, banner: &Banner) {
        if self.is_open() {
            return;
        }
        let asks = matches!(
            banner.origin,
            Origin::Claude(claude::Kind::Approval | claude::Kind::Question)
        );
        let session = banner.thread.strip_prefix("claude-").filter(|_| asks);
        if session.is_some_and(|id| self.ask(id.to_string())) || self.mode == Mode::Asking {
            return;
        }
        // A question's tool call is news a moment before its request is.
        self.arrival_ask = session.map(String::from);
        self.arrival = token();
        self.mode = Mode::Arrival;
        let hold = self.config.arrival_time(banner.origin, false);
        self.arrival_due = Instant::now() + hold;
        self.arrival_held = None;
        self.arrival_target = banner.activate.clone();
        let picture = picture(banner, &self.glyphs);
        let body = Body {
            width: ARRIVAL_WIDTH,
            height: self.height + ARRIVAL_DEPTH,
            radius: ARRIVAL_RADIUS,
        };
        let content = self.arrival_view(
            body,
            &banner.title,
            &banner.line(),
            banner.urgent(),
            picture.as_deref(),
            hold,
        );
        // A second arrival over the first is a new screen, not a redraw.
        if self
            .content
            .as_ref()
            .is_some_and(|(_, mode)| *mode == Mode::Arrival)
        {
            self.set_content(None);
        }
        self.set_content(Some((content, Mode::Arrival)));
        self.show_wings(false);
        self.transition(body);
        let arrival = self.arrival;
        self.after(hold, Event::ArrivalDone(arrival));
    }

    /// Drops down a session's request, behind any already down. False when
    /// the notch can't answer it.
    fn ask(&mut self, id: String) -> bool {
        if self.row(&id).is_none_or(|row| row.approval.is_none()) {
            return false;
        }
        if !self.asks.contains(&id) {
            self.asks.push(id);
        }
        self.mode = Mode::Asking;
        self.show_ask(false);
        true
    }

    /// The oldest request that dropped down and still waits, as its card in
    /// the panel. Answered here or in its session, or out of time, the next
    /// takes its place.
    fn show_ask(&mut self, force: bool) {
        let sessions = &self.panel_model.sessions;
        self.asks
            .retain(|id| sessions.iter().any(|s| s.id == *id && s.approval.is_some()));
        let Some(row) = self
            .asks
            .first()
            .and_then(|id| self.row(id))
            .map(panel_view::ask)
        else {
            self.close();
            return;
        };
        let more = self.asks.len() - 1;
        let asked = Asked {
            key: request_key(&row.id, row.request),
            step: self.question_step(&row),
            row: still(&row),
            more,
        };
        let old = self.asked.replace(asked.clone());
        let down = matches!(self.content, Some((_, Mode::Asking)));
        if down && !force && old.as_ref() == Some(&asked) {
            return;
        }
        let same = down
            && old
                .as_ref()
                .is_some_and(|old| old.key == asked.key && old.step == asked.step);
        let event = if row.ask.is_some() {
            RuleEvent::Question
        } else {
            RuleEvent::Approval
        };
        let of = Duration::from_secs_f64(self.config.rules.seconds_to_answer(event));
        if !same {
            self.asked_at = Instant::now();
            self.arrival = token();
            self.arrival_due = self.asked_at + of;
            self.arrival_held = None;
            self.after(of, Event::ArrivalDone(self.arrival));
            peal_proto::log!(
                "request dropped down, session {}, {more} more",
                crate::short(&row.id)
            );
        }
        let place = self
            .scrolled
            .iter()
            .find(|(key, _)| same && *key == asked.key)
            .map_or(0.0, |(_, scroll)| from_top(scroll));

        let p = self.palette;
        let content = self.blank_canvas();
        let (left, width) = ((CANVAS_WIDTH - ASK_WIDTH) / 2.0 + 14.0, ASK_WIDTH - 28.0);
        let camera_y = CANVAS_HEIGHT - self.height;
        if more > 0 {
            content.addSubview(&self.heading(
                &format!("{more} more after this"),
                rect(
                    left + 4.0,
                    camera_y + (self.height - 14.0) / 2.0,
                    (width - self.notch_width) / 2.0 - 8.0,
                    14.0,
                ),
            ));
        }
        let close = self.symbol_button(
            "chevron.up",
            "Not now",
            sel!(close:),
            p.secondary,
            rect(
                left + width - 28.0,
                camera_y + (self.height - 26.0) / 2.0,
                28.0,
                26.0,
            ),
        );
        rounded(&close, 7.0);
        self.hint(
            &close,
            "Not now. It isn't answered: it waits in the panel and in its session.",
        );
        content.addSubview(&close);

        let detail = self.row_detail(&row, width, DETAIL_LINES, place);
        let height = self.row_height(
            &row,
            detail.as_ref().map_or(0.0, |d| d.height),
            detail.as_ref().is_some_and(|d| d.inline),
        );
        self.elapsed = None;
        self.drawn_rows.clear();
        self.too_long = detail
            .iter()
            .filter(|d| d.too_long)
            .map(|_| row.id.clone())
            .collect();
        self.scrolled = detail
            .iter()
            .filter_map(|d| Some((asked.key.clone(), d.scroll.clone()?)))
            .collect();
        let y = camera_y - 2.0 - height;
        content.addSubview(&self.session_row(&row, detail, false, rect(left, y, width, height)));
        // Another request is a new screen, not a redraw.
        if down && !same {
            self.set_content(None);
        }
        let body = Body {
            width: ASK_WIDTH,
            height: CANVAS_HEIGHT - y + 12.0,
            radius: PANEL_RADIUS,
        };
        let left = self
            .arrival_due
            .saturating_duration_since(self.arrival_held.unwrap_or_else(Instant::now));
        content.addSubview(&self.countdown_line(body, left, of.max(left)));
        if self.arrival_held.is_some() {
            self.pause_countdown();
        }
        self.set_content(Some((content, Mode::Asking)));
        self.show_wings(false);
        self.transition(body);
    }

    /// A subagent finished: one grey ring out from the glyph, and the wings
    /// stay as they are. Open, the row's subagent chip already changed.
    pub fn ripple(&self) {
        if self.mode != Mode::Closed || self.model == NotchModel::Idle {
            return;
        }
        self.ripple.setBorderColor(Some(&rgb(self.palette.done)));
        ring_out(&self.ripple, reduce_motion());
    }

    /// The cursor moved over an arrival: it stays down, and its countdown
    /// stops, until the cursor leaves.
    fn hold_arrival(&mut self) {
        if self.arrival_held.is_some() || !self.inside {
            return;
        }
        self.arrival_held = Some(Instant::now());
        self.pause_countdown();
    }

    fn pause_countdown(&self) {
        if let Some(bar) = &self.countdown {
            let now = bar.convertTime_fromLayer(CACurrentMediaTime(), None);
            bar.setSpeed(0.0);
            bar.setTimeOffset(now);
        }
    }

    /// News or a request, down from the notch for its time.
    fn is_down(&self) -> bool {
        matches!(self.mode, Mode::Arrival | Mode::Asking)
    }

    /// Picks the countdown up where it stopped.
    fn release_arrival(&mut self) {
        let Some(held) = self.arrival_held.take() else {
            return;
        };
        if !self.is_down() {
            return;
        }
        let left = self.arrival_due.saturating_duration_since(held);
        self.arrival_due = Instant::now() + left;
        if let Some(bar) = &self.countdown {
            let paused = bar.timeOffset();
            bar.setSpeed(1.0);
            bar.setTimeOffset(0.0);
            bar.setBeginTime(0.0);
            let since = bar.convertTime_fromLayer(CACurrentMediaTime(), None) - paused;
            bar.setBeginTime(since);
        }
        self.arrival = token();
        let arrival = self.arrival;
        self.after(left, Event::ArrivalDone(arrival));
    }

    /// Called once a transition's animation has finished.
    pub fn settled(&mut self, generation: u64) {
        if generation == self.generation.get() {
            self.place_window(self.body);
            self.panel
                .setIgnoresMouseEvents(self.ignores_mouse(self.is_idle(self.body)));
            OPENING.set(None);
            self.release_click();
        }
    }

    fn can_open(&self) -> bool {
        !self.is_open()
            && self.mode != Mode::Asking
            && self.wings_model() != NotchModel::Idle
            && self.over_wings()
    }

    fn is_idle(&self, body: Body) -> bool {
        body.width <= self.notch_width && body.height <= self.height
    }

    /// The bare notch takes a click, to open with nothing going on, unless
    /// only the shortcut opens it. It sits over the camera housing, so
    /// there's nothing underneath to click. Hovering it never opens: the
    /// cursor crosses it on the way to the menu bar.
    fn ignores_mouse(&self, idle: bool) -> bool {
        idle && self.config.notch.open_on == OpenOn::Shortcut
    }

    fn open(&mut self, tab: Option<Tab>) {
        let tab = tab.unwrap_or_else(|| {
            let has_sessions = !self.panel_model.sessions.is_empty();
            let playing = self
                .panel_model
                .music
                .as_ref()
                .is_some_and(|m| m.track.playing);
            if playing && !has_sessions {
                Tab::Music
            } else if !has_sessions && self.shelf.transit().next().is_some() {
                Tab::Shelf
            } else {
                Tab::Sessions
            }
        });
        let force = self.mode != Mode::Open(tab);
        if self.mode == Mode::Settings || self.composing() {
            self.release_keyboard();
        }
        // The form goes with the tab you leave; the other drawers stay.
        if self.drawer == Some(Drawer::New) {
            self.drawer = None;
        }
        self.mode = Mode::Open(tab);
        self.show_open(tab, force);
    }

    fn close(&mut self) {
        self.mode = Mode::Closed;
        self.asks.clear();
        self.drawer = None;
        self.all = false;
        self.release_keyboard();
        self.show_closed();
    }

    /// The shortcut opens the Claude tab with the keyboard on the oldest
    /// request, and takes key focus without activating Peal, so the app you
    /// were in stays in front.
    fn open_for_keyboard(&mut self) {
        self.select(panel_view::first_selection(&self.panel_model));
        self.mode = Mode::Open(Tab::Sessions);
        self.take_keyboard();
        self.show_open(Tab::Sessions, true);
    }

    /// The New session form is in the drawer, and has the keyboard.
    fn composing(&self) -> bool {
        matches!(self.mode, Mode::Open(_)) && self.drawer == Some(Drawer::New)
    }

    /// The New session tab, with the keyboard in its field. The project list
    /// is read afresh each time it opens.
    fn open_new(&mut self) {
        let picked = self.compose.projects.get(self.compose.project).cloned();
        self.compose.projects = crate::dispatch::projects();
        self.compose.project = picked
            .and_then(|folder| self.compose.projects.iter().position(|p| *p == folder))
            .unwrap_or(0);
        if self.mode == Mode::Settings {
            self.release_keyboard();
        }
        self.mode = Mode::Open(Tab::Sessions);
        self.drawer = Some(Drawer::New);
        self.show_open(Tab::Sessions, true);
        self.take_keyboard();
        self.focus_prompt();
    }

    fn focus_prompt(&self) {
        if let Some(field) = &self.compose.prompt {
            self.panel.makeFirstResponder(Some(field));
        }
    }

    /// Keep awake's line on the closed notch, along the right wing's bottom
    /// edge like an arrival's countdown. Keep awake brings the wings out
    /// when nothing else has. A set time runs it down in the render server,
    /// with no ticks; otherwise it stays whole.
    fn show_awake_line(&self) {
        let line = &self.awake_line;
        line.removeAllAnimations();
        let awake = self
            .panel_model
            .awake
            .as_ref()
            .filter(|_| self.mode == Mode::Closed);
        let Some(awake) = awake else {
            without_actions(|| line.setOpacity(0.0));
            return;
        };
        // On the right wing's bottom edge: inside the notch's outline it
        // would be behind the camera housing, and the notch never grows.
        if !matches!(self.model, NotchModel::Wings { .. }) {
            without_actions(|| line.setOpacity(0.0));
            return;
        }
        let frame = rect(
            CANVAS_WIDTH / 2.0 + self.notch_width / 2.0 + 8.0,
            CANVAS_HEIGHT - self.height + 1.0,
            WING - 16.0,
            1.5,
        );
        // Toward the camera, as the arrival's line runs.
        let anchor = CGPoint::new(0.0, 0.5);
        without_actions(|| {
            line.setBackgroundColor(Some(&rgb(self.palette.secondary)));
            // A frame can't be set through the run-down's end transform.
            line.setTransform(CATransform3D::new_scale(1.0, 1.0, 1.0));
            line.setAnchorPoint(anchor);
            line.setFrame(frame);
            line.setOpacity(1.0);
        });
        if let AwakeRow::Left { left, of } = awake {
            let share = left.as_secs_f64() / of.as_secs_f64().max(1.0);
            let run_down =
                CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.scale.x")));
            unsafe {
                run_down.setFromValue(Some(NSNumber::new_f64(share).as_ref()));
                run_down.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
                run_down.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
                    kCAMediaTimingFunctionLinear,
                )));
            }
            run_down.setDuration(left.as_secs_f64());
            without_actions(|| line.setTransform(CATransform3D::new_scale(0.0, 1.0, 1.0)));
            line.addAnimation_forKey(&run_down, Some(ns_string!("awake")));
        }
    }

    /// The open tab again, now: for what only the notch knows changed.
    fn redraw_open(&mut self) {
        match self.mode {
            Mode::Open(tab) => self.show_open(tab, true),
            Mode::Asking => self.show_ask(true),
            _ => {}
        }
        if self.composing() {
            self.focus_prompt();
        }
    }

    fn redraw_new(&mut self) {
        self.redraw_open();
    }

    /// How starting a dispatched session went. Started, it shows up in the
    /// Claude tab within a second or two, as its first hooks arrive.
    pub fn dispatched(&mut self, result: Result<(), String>) {
        self.compose.starting = false;
        match result {
            Ok(()) => {
                self.compose.error = None;
                if let Some(field) = &self.compose.prompt {
                    field.setStringValue(ns_string!(""));
                }
                if self.composing() {
                    self.drawer = None;
                    self.release_keyboard();
                    self.redraw_open();
                }
            }
            Err(error) => {
                self.compose.error = Some(error);
                if self.composing() {
                    self.redraw_new();
                }
            }
        }
    }

    fn take_keyboard(&mut self) {
        self.keyboard = true;
        KEYABLE.set(true);
        self.panel.makeKeyWindow();
        self.panel.makeFirstResponder(Some(&self.canvas));
    }

    fn release_keyboard(&mut self) {
        self.selected = None;
        if !self.keyboard {
            return;
        }
        self.keyboard = false;
        KEYABLE.set(false);
        if self.panel.isKeyWindow() {
            // Ordering the key panel out hands the keyboard back to the app
            // in front; ordering it straight back in, in the same turn, keeps
            // the notch on screen.
            self.panel.orderOut(None);
            self.panel.orderFrontRegardless();
            crate::space::pin(&self.panel);
        }
    }

    /// Return allows, never denies: a key pressed by mistake should cost
    /// nothing. Escape only closes.
    fn key(&mut self, code: u16) -> Option<Effect> {
        if !self.keyboard {
            return None;
        }
        if code == KEY_ESCAPE {
            self.close();
            return None;
        }
        // The rest answer or move among the rows: only while they show.
        if self.mode != Mode::Open(Tab::Sessions) || self.composing() {
            return None;
        }
        match code {
            KEY_UP | KEY_DOWN => {
                let next = match self.selection() {
                    Some(selected) => {
                        let rows: Vec<&str> =
                            self.drawn().iter().map(|row| row.id.as_str()).collect();
                        panel_view::step(&rows, &selected, code == KEY_UP)
                            .or_else(|| panel_view::first_selection(&self.panel_model))
                    }
                    None => panel_view::first_selection(&self.panel_model),
                };
                if next != self.selection() {
                    self.select(next);
                    self.show_open(Tab::Sessions, true);
                }
            }
            // Only the session the keyboard is on: if it was answered
            // elsewhere, Return does nothing until you pick another.
            KEY_1 | KEY_2 | KEY_3 | KEY_4 if self.picking_wake() => {
                let number = [KEY_1, KEY_2, KEY_3, KEY_4]
                    .iter()
                    .position(|&key| key == code)?
                    + 1;
                let id = self
                    .shown
                    .as_ref()?
                    .rows
                    .iter()
                    .find(|row| row.pick == Some(number))?
                    .id
                    .clone();
                return Some(Effect::Wake(Some(id)));
            }
            KEY_1 | KEY_2 | KEY_3 | KEY_4 => {
                let selected = self.drawn_selection()?;
                let request = self.selected.as_ref()?.1?;
                if !matches!(self.row(&selected)?.ask, Some(Ask::Questions(_))) {
                    return None;
                }
                let option = [KEY_1, KEY_2, KEY_3, KEY_4]
                    .iter()
                    .position(|&key| key == code)?;
                return self.act(Action::AnswerQuestion(selected, request, option));
            }
            KEY_RETURN | KEY_ENTER => {
                let selected = self.drawn_selection()?;
                let request = self.selected.as_ref()?.1?;
                // A question has no answer Return could stand for, only a
                // step past the options picked.
                if matches!(self.row(&selected)?.ask, Some(Ask::Questions(_))) {
                    return self.act(Action::QuestionNext(selected, request));
                }
                let effect = self.answer(&selected, request, Decision::Allow);
                // The model is from before the answer: the same session
                // still waiting on another call counts too.
                let more = panel_view::shown(&self.panel_model, self.row_limits())
                    .iter()
                    .any(|s| s.approval.is_some() && (s.id != selected || s.waits > 1));
                if effect.is_some() && !more {
                    self.close();
                }
                return effect;
            }
            _ => {}
        }
        None
    }

    fn act(&mut self, action: Action) -> Option<Effect> {
        if self.mode == Mode::Asking {
            if matches!(action, Action::Close) {
                peal_proto::log!("requests put away unanswered: {}", self.asks.len());
            } else if self.asked_at.elapsed() < ASK_SETTLE {
                return None;
            }
        }
        self.acted = Some(Instant::now());
        self.hide_hint();
        match action {
            Action::ShowSessions => self.open(Some(Tab::Sessions)),
            Action::ShowMusic => self.open(Some(Tab::Music)),
            Action::Close => self.close(),
            Action::OpenSession(id) => {
                let row = self
                    .panel_model
                    .sessions
                    .iter()
                    .find(|s| s.id == id)?
                    .clone();
                self.close();
                return Some(Effect::Activate(Activate {
                    bundle_id: row.host?,
                    folder: Some(row.folder),
                    session: row.in_app.then_some(row.id),
                    tty: row.tty,
                }));
            }
            Action::Row(id) => {
                let expandable = self
                    .shown
                    .as_ref()
                    .and_then(|view| view.rows.iter().find(|row| row.id == id))
                    .is_some_and(RowView::expandable);
                if !expandable {
                    return self.act(Action::OpenSession(id));
                }
                // One row open at a time: opening another closes this one.
                self.expanded = if self.expanded.as_deref() == Some(id.as_str()) {
                    None
                } else {
                    Some(id)
                };
                self.redraw_open();
            }
            Action::AllowAll(members) => {
                // They all ask for the same: one row that shows it is enough.
                if !members.iter().any(|(id, _)| self.is_drawn(id)) {
                    return None;
                }
                // Only the requests still waiting; the rest were answered
                // elsewhere meanwhile.
                let members: Vec<(String, u64)> = members
                    .into_iter()
                    .filter(|(id, request)| self.answer(id, *request, Decision::Allow).is_some())
                    .collect();
                return (!members.is_empty()).then_some(Effect::AnswerAll(members));
            }
            Action::UsageMenu => {
                self.toggle_drawer(Drawer::Usage);
                return (self.drawer == Some(Drawer::Usage)).then_some(Effect::FetchUsage);
            }
            Action::WakeDrawer => self.toggle_drawer(Drawer::Wake),
            Action::ShowAll => {
                self.all = !self.all;
                self.redraw_open();
            }
            Action::Allow(id, request) => return self.answer(&id, request, Decision::Allow),
            Action::AllowAlways(id, request) => {
                return self.answer(&id, request, Decision::AllowAlways);
            }
            Action::Deny(id, request) => return self.answer(&id, request, Decision::Deny),
            Action::AnswerQuestion(id, request, option) => {
                let Some(Ask::Questions(questions)) = self.row(&id)?.ask.clone() else {
                    return None;
                };
                let mut state = self.answering_of(&id, Some(request), questions.len());
                let question = questions.get(state.step)?;
                if option >= question.options.len() {
                    return None;
                }
                let picked = &mut state.picked[state.step];
                if question.multi {
                    match picked.iter().position(|&at| at == option) {
                        Some(at) => {
                            picked.remove(at);
                        }
                        None => {
                            picked.push(option);
                            picked.sort_unstable();
                        }
                    }
                    self.keep_answering(&id, Some(request), state);
                    self.redraw_open();
                    return None;
                }
                *picked = vec![option];
                return self.next_question(&id, request, &questions, state);
            }
            Action::QuestionNext(id, request) => {
                let Some(Ask::Questions(questions)) = self.row(&id)?.ask.clone() else {
                    return None;
                };
                let state = self.answering_of(&id, Some(request), questions.len());
                if state.picked.get(state.step)?.is_empty() {
                    return None;
                }
                return self.next_question(&id, request, &questions, state);
            }
            Action::QuestionBack(id, request) => {
                let Some(Ask::Questions(questions)) = self.row(&id)?.ask.clone() else {
                    return None;
                };
                let mut state = self.answering_of(&id, Some(request), questions.len());
                state.step = state.step.saturating_sub(1);
                self.keep_answering(&id, Some(request), state);
                self.redraw_open();
                return None;
            }
            Action::ApproveAcceptEdits(id, request) => {
                return self.answer(&id, request, Decision::AllowAcceptEdits);
            }
            Action::KeepPlanning(id, request) => {
                return self.answer(&id, request, Decision::KeepPlanning);
            }
            Action::PlayPause => return Some(Effect::Spotify("playpause")),
            Action::Next => return Some(Effect::Spotify("next track")),
            Action::Previous => return Some(Effect::Spotify("previous track")),
            Action::OpenSpotify => {
                self.close();
                return Some(Effect::Activate(Activate {
                    bundle_id: crate::spotify::BUNDLE_ID.into(),
                    folder: None,
                    session: None,
                    tty: None,
                }));
            }
            Action::Settings => {
                self.show_settings();
                self.take_keyboard();
                // A release shouldn't wait a day to show up where you look.
                let stale = crate::update::last_checked()
                    .is_none_or(|at| at.elapsed().unwrap_or_default() > UPDATE_RECHECK);
                if stale && self.update.is_none() && !self.checking {
                    self.checking = true;
                    return Some(Effect::CheckUpdate);
                }
            }
            Action::CheckUpdate => {
                self.checking = true;
                self.show_settings();
                return Some(Effect::CheckUpdate);
            }
            Action::Toggle(index, on) => {
                return self.change(Change::Switch(*Switch::ALL.get(index)?, on));
            }
            Action::OpenOn(index) => return self.change(Change::OpenOn(*OPEN_ON.get(index)?)),
            Action::NoNotch(index) => return self.change(Change::NoNotch(*NO_NOTCH.get(index)?)),
            Action::Theme(index) => return self.change(Change::Theme(*Theme::ALL.get(index)?)),
            Action::Accent(index) => return self.change(Change::Accent(*ACCENTS.get(index)?)),
            Action::RuleShow(event, segment) => {
                let event = *RuleEvent::ALL.get(event)?;
                let (show, _) = *rule_shows(event).get(segment)?;
                return self.change(Change::Rule(event, RuleChange::Show(show)));
            }
            Action::RuleSeconds(event, item) => {
                let event = *RuleEvent::ALL.get(event)?;
                let seconds = *rule_seconds(&self.config, event).get(item)?;
                let change = if self.config.answers(event) {
                    RuleChange::SecondsToAnswer(seconds)
                } else {
                    RuleChange::Seconds(seconds)
                };
                return self.change(Change::Rule(event, change));
            }
            Action::RuleSound(event, item) => {
                let event = *RuleEvent::ALL.get(event)?;
                let name = sound_choices().nth(item)?;
                let effect = self.change(Change::Rule(event, RuleChange::Sound(name.into())));
                play(self.config.rules.sound(event));
                return effect;
            }
            Action::RuleThrough(event, on) => {
                let event = *RuleEvent::ALL.get(event)?;
                return self.change(Change::Rule(event, RuleChange::ThroughQuietHours(on)));
            }
            Action::QuietFrom(item) => {
                let time = quiet_times(&self.config.quiet_hours.from)
                    .get(item)?
                    .clone();
                return self.change(Change::QuietFrom(time));
            }
            Action::QuietTo(item) => {
                let time = quiet_times(&self.config.quiet_hours.to).get(item)?.clone();
                return self.change(Change::QuietTo(time));
            }
            Action::Alert(tag, picked) => {
                let picker = *AlertPicker::ALL.get(tag)?;
                let choices = picker.choices(&self.config);
                let picked = picked
                    .iter()
                    .filter_map(|i| choices.get(*i).copied())
                    .collect();
                return self.change(Change::Alert(picker.change(picked)?));
            }
            Action::SettingsPage(page) => {
                self.settings_page = page.min(SETTINGS_PAGES.len() - 1);
                self.show_settings();
            }
            Action::Shell(add) => {
                let cli = crate::update::cli()?;
                std::thread::spawn(move || {
                    let _ = std::process::Command::new(cli)
                        .arg(if add {
                            "install-shell"
                        } else {
                            "uninstall-shell"
                        })
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                    DispatchQueue::main()
                        .exec_async(|| crate::notch_event(Event::Action(Action::ShellChanged)));
                });
            }
            Action::ShellChanged => {
                if self.mode == Mode::Settings {
                    self.show_settings();
                }
            }
            Action::Guard(lane, choice) => {
                let lane = *Lane::ALL.get(lane)?;
                let rule = *guard_rules(lane).get(choice)?;
                return self.change(Change::Guard(lane, rule));
            }
            Action::Reveal => return Some(Effect::RevealConfig),
            Action::RevealLog => return Some(Effect::RevealLog),
            Action::Quit => return Some(Effect::Quit),
            Action::Update => {
                let (_, installing) = self.update.as_mut()?;
                if *installing {
                    return None;
                }
                *installing = true;
                self.update_failed = None;
                self.show_settings();
                return Some(Effect::Update);
            }
            Action::ReleaseNotes => {
                return Some(Effect::ReleaseNotes(self.update.as_ref()?.0.clone()));
            }
            Action::ShowNew => {
                if self.composing() {
                    self.toggle_drawer(Drawer::New);
                } else {
                    self.open_new();
                }
            }
            Action::ShowShelf => self.open(Some(Tab::Shelf)),
            Action::Wake(id) => {
                let on = self
                    .panel_model
                    .wake
                    .as_ref()
                    .is_some_and(|(woken, _, _)| *woken == id);
                return Some(Effect::Wake((!on).then_some(id)));
            }
            Action::StopWake => return Some(Effect::Wake(None)),
            Action::SlowAfter(index) => {
                return self.change(Change::SlowAfter(*config::SLOW_AFTER.get(index)?));
            }
            Action::Ignore(typed) => {
                let programs: Vec<String> = typed
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|p| !p.is_empty())
                    .map(String::from)
                    .collect();
                if programs == self.config.commands.ignore {
                    return None;
                }
                return self.change(Change::Ignore(programs));
            }
            Action::ShelfPin(id, pinned) => {
                if self.shelf.set_pinned(id, pinned) {
                    self.shelf.save();
                }
                self.shelf_changed();
            }
            Action::ShelfCopy(id) => copy_file(&self.shelf.get(id)?.path),
            Action::ShelfReveal(id) => {
                let url = NSURL::fileURLWithPath(&NSString::from_str(
                    &self.shelf.get(id)?.path.to_string_lossy(),
                ));
                NSWorkspace::sharedWorkspace()
                    .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
            }
            Action::ShelfRemove(id) => {
                self.shelf.remove(id);
                self.shelf.save();
                self.shelf_changed();
            }
            Action::DispatchProject(index) => {
                self.compose.project = index;
                self.redraw_new();
            }
            Action::DispatchWorktree => {
                self.compose.separate = !self.compose.separate;
                self.redraw_new();
            }
            Action::Run(session, act) => return Some(Effect::Run(session, act)),
            Action::DispatchMode(mode) => {
                self.compose.mode = mode;
                self.redraw_new();
            }
            Action::DispatchStart => {
                let prompt = self.compose.prompt.as_ref()?.stringValue().to_string();
                let prompt = prompt.trim();
                let folder = self.compose.projects.get(self.compose.project)?;
                if prompt.is_empty() || self.compose.starting {
                    return None;
                }
                let start = Effect::Dispatch {
                    folder: folder.clone(),
                    prompt: prompt.to_string(),
                    mode: crate::dispatch::MODES.get(self.compose.mode)?.1,
                    worktree: self.compose.separate,
                };
                self.compose.starting = true;
                self.compose.error = None;
                self.redraw_new();
                return Some(start);
            }
            Action::AwakeMenu => self.toggle_drawer(Drawer::Awake),
            Action::KeepAwake(choice) => {
                let lid = match choice.as_str() {
                    "lid:off" => Some(Lid::Off),
                    "lid:charger" => Some(Lid::Charger),
                    "lid:battery" => Some(Lid::Battery),
                    _ => None,
                };
                // The lid and added time are tweaks to what's on: the strip
                // stays open for them.
                if let Some(lid) = lid {
                    return Some(Effect::Lid(lid));
                }
                if let Some(("add", secs)) = choice.split_once(':') {
                    return Some(Effect::AddAwake(Duration::from_secs(secs.parse().ok()?)));
                }
                if self.drawer == Some(Drawer::Awake) {
                    self.drawer = None;
                }
                self.redraw_open();
                let awake = match choice.split_once(':') {
                    Some(("for", secs)) => {
                        let length = Duration::from_secs(secs.parse().ok()?);
                        Some(KeepAwake::For {
                            until: Instant::now() + length,
                            length,
                        })
                    }
                    Some(("session", id)) => Some(KeepAwake::Session(id.to_string())),
                    _ if choice == "all" => Some(KeepAwake::Sessions),
                    _ if choice == "always" => Some(KeepAwake::Always),
                    _ => None,
                };
                return Some(Effect::KeepAwake(awake));
            }
        }
        None
    }

    /// What a control is for, said on hover and to VoiceOver: icons, counts
    /// and short labels don't say it themselves. Kept as the view's
    /// accessibility help; the bubble reads it from there.
    /// What VoiceOver calls a control that shows only a symbol or a drawing.
    fn name(&self, view: &NSView, text: &str) {
        let _: () = unsafe { msg_send![view, setAccessibilityLabel: &*NSString::from_str(text)] };
    }

    fn hint(&self, view: &NSView, text: &str) {
        let _: () = unsafe { msg_send![view, setAccessibilityHelp: &*NSString::from_str(text)] };
    }

    /// The hint under the cursor: the deepest view there that has one.
    fn hint_at(&self) -> Option<(Retained<NSView>, String)> {
        let (content, _) = self.content.as_ref()?;
        let point = self
            .clip
            .convertPoint_fromView(self.panel.mouseLocationOutsideOfEventStream(), None);
        let mut view = content.hitTest(point)?;
        loop {
            let help: Option<Retained<NSString>> = unsafe { msg_send![&*view, accessibilityHelp] };
            if let Some(help) = help.filter(|help| help.length() > 0) {
                return Some((view, help.to_string()));
            }
            if *view == **content {
                return None;
            }
            view = unsafe { view.superview() }?;
        }
    }

    /// The cursor moved over the open panel: a new hint is shown after a
    /// pause, as a tooltip would be; leaving it takes the bubble away.
    fn hover_hint(&mut self) {
        if !self.is_open() && self.mode != Mode::Asking {
            return;
        }
        let under = self
            .hint_at()
            .map(|(view, _)| Retained::as_ptr(&view) as usize);
        if under == self.hinted.as_ref().map(|(view, _)| *view) {
            return;
        }
        self.hide_hint();
        if let Some(view) = under {
            let token = token();
            self.hinted = Some((view, token));
            self.after(HINT_DELAY, Event::Hint(token));
        }
    }

    fn show_hint(&mut self, token: u64) {
        if self.hinted.as_ref().map(|(_, t)| *t) != Some(token) {
            return;
        }
        let Some((view, text)) = self.hint_at() else {
            return;
        };
        if Some(Retained::as_ptr(&view) as usize) != self.hinted.as_ref().map(|(view, _)| *view) {
            return;
        }
        let p = self.palette;
        let label = NSTextField::wrappingLabelWithString(&NSString::from_str(&text), self.mtm);
        label.setFont(Some(&self.font(11.5, Weight::Regular)));
        label.setTextColor(Some(&ns_color(p.primary)));
        label.setPreferredMaxLayoutWidth(HINT_WIDTH);
        let size: CGSize =
            unsafe { msg_send![&*label, sizeThatFits: CGSize::new(HINT_WIDTH, 1_000.0)] };
        let (w, h) = (size.width.ceil() + 20.0, size.height.ceil() + 12.0);
        let at = view.convertRect_toView(view.bounds(), Some(&self.clip));
        let panel_left = (CANVAS_WIDTH - self.body.width) / 2.0 + 8.0;
        let panel_right = panel_left + self.body.width - 16.0;
        let x = (at.origin.x + at.size.width / 2.0 - w / 2.0).clamp(panel_left, panel_right - w);
        let bottom = CANVAS_HEIGHT - self.body.height + 8.0;
        // Under what it explains, unless that runs off the panel.
        let below = at.origin.y - 6.0 - h;
        let y = if below >= bottom {
            below
        } else {
            at.origin.y + at.size.height + 6.0
        };
        let bubble = self.box_view(rect(x, y, w, h), HINT_FILL, 8.0);
        if let Some(layer) = bubble.layer() {
            layer.setBorderWidth(0.5);
            layer.setBorderColor(Some(&cg(HAIRLINE)));
        }
        label.setFrame(rect(10.0, 6.0, w - 20.0, h - 12.0));
        bubble.addSubview(&label);
        self.clip.addSubview(&bubble);
        if !reduce_motion()
            && let Some(layer) = bubble.layer()
        {
            let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
            unsafe {
                fade.setFromValue(Some(NSNumber::new_f64(0.0).as_ref()));
                fade.setToValue(Some(NSNumber::new_f64(1.0).as_ref()));
            }
            fade.setDuration(0.12);
            layer.addAnimation_forKey(&fade, Some(ns_string!("fade")));
        }
        self.bubble = Some(bubble);
    }

    fn hide_hint(&mut self) {
        self.hinted = None;
        if let Some(bubble) = self.bubble.take() {
            bubble.removeFromSuperview();
        }
    }

    /// One drawer at a time: opening one closes the other, and the form
    /// gives the keyboard back as it goes.
    fn toggle_drawer(&mut self, drawer: Drawer) {
        let leaving_form = self.composing();
        self.drawer = (self.drawer != Some(drawer)).then_some(drawer);
        if leaving_form && !self.composing() {
            self.release_keyboard();
        }
        if self.mode != Mode::Open(Tab::Sessions) && matches!(drawer, Drawer::New | Drawer::Wake) {
            self.mode = Mode::Open(Tab::Sessions);
        }
        self.redraw_open();
    }

    fn select(&mut self, id: Option<String>) {
        self.selected = id.map(|id| {
            let request = self.row(&id).and_then(|row| row.request);
            (id, request)
        });
    }

    /// The selected session, while it still shows the request it had when
    /// it was selected.
    fn selection(&self) -> Option<String> {
        let (id, request) = self.selected.as_ref()?;
        (self.row(id)?.request == *request).then(|| id.clone())
    }

    /// The rows on the canvas: those past its end are only counted.
    fn drawn(&self) -> &[RowView] {
        let rows = self.shown.as_ref().map_or(&[][..], |view| &view.rows);
        &rows[..self.drawn_rows.len().min(rows.len())]
    }

    fn is_drawn(&self, id: &str) -> bool {
        self.drawn().iter().any(|row| row.id == id)
    }

    /// The selected session, if you can see what a key would answer.
    fn drawn_selection(&self) -> Option<String> {
        self.selection().filter(|id| self.is_drawn(id))
    }

    /// The picks so far on a request of questions, or none yet.
    fn answering_of(&self, id: &str, request: Option<u64>, questions: usize) -> Answering {
        let key = request_key(id, request);
        let mut state = self
            .answering
            .iter()
            .find(|(at, _)| *at == key)
            .map(|(_, state)| state.clone())
            .unwrap_or_default();
        state.picked.resize(questions, Vec::new());
        state.step = state.step.min(questions.saturating_sub(1));
        state
    }

    fn question_step(&self, row: &RowView) -> usize {
        match &row.ask {
            Some(Ask::Questions(questions)) => {
                self.answering_of(&row.id, row.request, questions.len())
                    .step
            }
            _ => 0,
        }
    }

    /// The question on screen, in place of the request's first.
    fn question_text(&self, row: &RowView) -> Option<String> {
        let Some(Ask::Questions(questions)) = &row.ask else {
            return None;
        };
        Some(questions.get(self.question_step(row))?.question.clone())
    }

    fn keep_answering(&mut self, id: &str, request: Option<u64>, state: Answering) {
        let key = request_key(id, request);
        // Only requests still waiting keep their picks.
        let waiting: Vec<String> = self
            .panel_model
            .sessions
            .iter()
            .filter(|s| s.approval.is_some())
            .map(|s| request_key(&s.id, s.request))
            .collect();
        self.answering
            .retain(|(at, _)| *at != key && waiting.contains(at));
        self.answering.push((key, state));
    }

    /// The next question, or every answer once the last one has its pick.
    fn next_question(
        &mut self,
        id: &str,
        request: u64,
        questions: &[claude::Question],
        mut state: Answering,
    ) -> Option<Effect> {
        if state.step + 1 < questions.len() {
            state.step += 1;
            self.keep_answering(id, Some(request), state);
            self.redraw_open();
            return None;
        }
        let answers = claude::answers(questions, &state.picked)?;
        let key = request_key(id, Some(request));
        self.answering.retain(|(at, _)| *at != key);
        self.answer(id, request, Decision::Answer(answers))
    }

    fn row(&self, id: &str) -> Option<&SessionRow> {
        self.panel_model.sessions.iter().find(|s| s.id == id)
    }

    /// Only the request that was on screen, and never Allow for one too long
    /// to show whole.
    fn answer(&self, id: &str, request: u64, decision: Decision) -> Option<Effect> {
        let row = self.row(id)?;
        row.approval?;
        if row.request != Some(request)
            || (matches!(
                decision,
                Decision::Allow | Decision::AllowAlways | Decision::AllowAcceptEdits
            ) && self.too_long.iter().any(|long| long == id))
        {
            return None;
        }
        Some(Effect::Answer {
            session: row.id.clone(),
            request,
            decision,
        })
    }

    /// The panel's copy changes at once, so the owner's echo of it doesn't
    /// rebuild the controls.
    fn change(&mut self, change: Change) -> Option<Effect> {
        self.config.apply(change.clone());
        // These change what other controls on the page offer.
        let reaches = matches!(
            change,
            Change::Rule(
                _,
                RuleChange::Show(_) | RuleChange::Seconds(_) | RuleChange::SecondsToAnswer(_)
            ) | Change::QuietFrom(_)
                | Change::QuietTo(_)
                | Change::Alert(_)
        );
        if (self.restyle() || reaches) && self.mode == Mode::Settings {
            self.show_settings();
        }
        Some(Effect::Configure(change))
    }

    /// Picks up a new theme or accent. True if anything looks different.
    fn restyle(&mut self) -> bool {
        let palette = theme::palette(self.config.look, has_glass());
        if palette == self.palette {
            return false;
        }
        self.palette = palette;
        self.right = None;
        match self.mode {
            Mode::Closed => self.show_closed(),
            Mode::Open(tab) => self.show_open(tab, true),
            Mode::Asking => self.show_ask(true),
            Mode::Arrival | Mode::Settings => {}
        }
        true
    }

    fn show_closed(&mut self) {
        OPENING.set(None);
        self.held_click = None;
        let sliver_width = self.show_sliver();
        self.elapsed = None;
        let sliver_height = self.height + SLIVER_TOP + TILE_HEIGHT + SLIVER_SIDE;
        let with_sliver = move |body: Body| match sliver_width {
            Some(width) => Body {
                width: body.width.max(width),
                height: sliver_height,
                radius: SLIVER_RADIUS,
            },
            None => body,
        };
        match self.wings_model() {
            NotchModel::Idle => {
                self.show_wings(false);
                self.wings_shown = false;
                self.transition(with_sliver(Body {
                    width: self.notch_width,
                    height: self.height,
                    radius: 8.0,
                }));
            }
            NotchModel::Wings { left, right } => {
                let wings = Body {
                    width: self.notch_width + 2.0 * WING,
                    height: self.height,
                    radius: 10.0,
                };
                let appearing = !self.wings_shown;
                self.wings_shown = true;
                // Content that appears is laid out where it lands; content
                // already showing moves and crossfades to its new place.
                if appearing {
                    self.right = None;
                    without_actions(|| self.show_wing_content(&left, right));
                } else {
                    self.show_wing_content(&left, right);
                }
                if appearing {
                    // Coming down from a panel or an arrival, the shape needs
                    // longer to reach the wings than growing out of the notch.
                    let delay = if self.body.height > self.height {
                        0.2
                    } else {
                        CONTENT_DELAY
                    };
                    let center = CANVAS_WIDTH / 2.0;
                    let layers = std::iter::once(&*self.icon)
                        .chain(self.status.all())
                        .chain(self.bars.iter().map(|bar| &**bar));
                    for layer in layers {
                        // Out from under the camera, toward the wing's edge.
                        let toward = if layer.frame().origin.x < center {
                            SLIDE
                        } else {
                            -SLIDE
                        };
                        appear(layer, delay, toward);
                    }
                }
                self.transition(with_sliver(wings));
            }
        }
    }

    /// The store's wings, with the shelf put in: before Claude working on
    /// the left, and alone when nothing else has the wings.
    fn wings_model(&self) -> NotchModel {
        let held = self.shelf.transit().count();
        match self.model.clone() {
            NotchModel::Idle if held > 0 => NotchModel::Wings {
                left: Left::Shelf(held),
                right: Right::Empty,
            },
            NotchModel::Wings {
                left: Left::Claude { needs_you: false },
                right,
            } if held > 0 => NotchModel::Wings {
                left: Left::Shelf(held),
                right,
            },
            model => model,
        }
    }

    /// Whether the sliver shows its items: while something is dragged over
    /// or out, or the cursor is on a notch that a hover doesn't open.
    fn sliver_open(&self) -> bool {
        self.drop_hover
            || DRAGGING_OUT.get()
            || (self.inside && self.config.notch.open_on != OpenOn::Hover)
    }

    /// The sliver under the closed notch, with the items in transit and,
    /// while something is dragged over, a slot for it. Its width, if it
    /// shows. Left as it is when nothing in it changed, so an item isn't
    /// replaced under the cursor, nor one being dragged out.
    fn show_sliver(&mut self) -> Option<CGFloat> {
        if self.shelf.prune() {
            self.shelf.save();
            self.drop_thumbs();
        }
        let ids: Vec<u64> = if self.sliver_open() {
            self.shelf.transit().map(|item| item.id).collect()
        } else {
            Vec::new()
        };
        let slots = ids.len() + usize::from(self.drop_hover);
        let width = (slots > 0).then(|| {
            slots as CGFloat * TILE_WIDTH + (slots - 1) as CGFloat * TILE_GAP + 2.0 * SLIVER_SIDE
        });
        let key = width.map(|_| (ids, self.drop_hover));
        let drawn = matches!(self.content, Some((_, Mode::Closed)));
        if drawn && (key == self.sliver_drawn || DRAGGING_OUT.get()) {
            return width;
        }
        let view = key.as_ref().map(|(ids, slot)| self.sliver_view(ids, *slot));
        self.set_content(view.map(|view| (view, Mode::Closed)));
        self.sliver_drawn = key;
        width
    }

    fn sliver_view(&self, ids: &[u64], slot: bool) -> Retained<NSView> {
        let content = self.blank_canvas();
        let slots = ids.len() + usize::from(slot);
        let total = slots as CGFloat * TILE_WIDTH + (slots - 1) as CGFloat * TILE_GAP;
        let mut x = (CANVAS_WIDTH - total) / 2.0;
        let y = CANVAS_HEIGHT - self.height - SLIVER_TOP - TILE_HEIGHT;
        for item in ids.iter().filter_map(|id| self.shelf.get(*id)) {
            content.addSubview(&self.shelf_tile(item, rect(x, y, TILE_WIDTH, TILE_HEIGHT)));
            x += TILE_WIDTH + TILE_GAP;
        }
        if slot {
            let full = !self.shelf.has_room();
            content.addSubview(&self.drop_slot(
                if full { "Full" } else { "Drop" },
                rect(x, y, TILE_WIDTH, TILE_HEIGHT),
            ));
        }
        content
    }

    /// The session list's limits, until "+N more" lifts them.
    fn row_limits(&self) -> Option<config::PanelConfig> {
        (!self.all).then_some(self.config.panel)
    }

    /// Rebuilds the panel only when what it says has changed, so a click is
    /// never lost to a button being replaced underneath it.
    fn show_open(&mut self, tab: Tab, force: bool) {
        // Every request is in the panel.
        self.asks.clear();
        let since = std::mem::replace(&mut self.modelled, Instant::now()).elapsed();
        if let Some(music) = &mut self.panel_model.music {
            music.track.play_on(since);
        }
        let selected = self.selection();
        let mut view = panel_view::view(
            &self.panel_model,
            panel_view::Shown {
                tab,
                drawer: self.drawer,
                selected: selected.as_deref(),
                expanded: self.expanded.as_deref(),
                all: self.all,
                trace: self.config.guard.trace,
                limits: self.config.panel,
            },
        );
        self.dress_rows(&mut view);
        if !force && self.shown.as_ref().map(structure) == Some(structure(&view)) {
            return;
        }
        if !force && self.redraw_rows(&view) {
            self.shown = Some(view);
            return;
        }
        // A rebuild would pull the field, and what you're typing into it,
        // out from under you: the list catches up when the form closes.
        if !force && self.composing() {
            return;
        }
        let arrived: Vec<&str> = match &self.shown {
            Some(shown) if !force && shown.tab == view.tab => view
                .rows
                .iter()
                .filter(|row| shown.rows.iter().all(|old| old.id != row.id))
                .map(|row| row.id.as_str())
                .collect(),
            _ => Vec::new(),
        };
        let opening = !matches!(self.content, Some((_, Mode::Open(_))));
        let (content, height) = self.panel_view(&view, &arrived, opening);
        self.set_content(Some((content, Mode::Open(tab))));
        self.shown = Some(view);
        self.show_wings(false);
        self.transition(Body {
            width: PANEL_WIDTH,
            height,
            radius: PANEL_RADIUS,
        });
    }

    /// What only the notch knows about each row: wake me.
    fn dress_rows(&self, view: &mut PanelView) {
        let wake = self.panel_model.wake.as_ref().map(|(id, _, _)| id.as_str());
        let picking = self.picking_wake();
        let mut pick = 0;
        for row in &mut view.rows {
            row.wake = match wake {
                Some(woken) if woken == row.id => Some(true),
                _ if !row.compact && row.mid_turn && row.approval.is_none() => Some(false),
                _ => None,
            };
            if picking && row.wake.is_some() {
                pick += 1;
                row.pick = (pick <= 4).then_some(pick);
            }
            // What got through the wait, a request for Touch ID, isn't dimmed.
            row.dimmed = wake.is_some_and(|woken| woken != row.id) && row.approval.is_none();
        }
    }

    /// ⌃⌥W found several working and none picked: the drawer asks which.
    fn picking_wake(&self) -> bool {
        self.drawer == Some(Drawer::Wake) && self.panel_model.wake.is_none()
    }

    fn show_settings(&mut self) {
        self.mode = Mode::Settings;
        self.selected = None;
        let (content, height) = match self.settings_page {
            1 => self.claude_view(),
            2 => self.alerts_view(),
            3 => self.guard_view(),
            4 => self.commands_view(),
            ABOUT_PAGE => self.about_view(),
            _ => self.settings_view(),
        };
        self.set_content(Some((content, Mode::Settings)));
        self.show_wings(false);
        self.transition(Body {
            width: PANEL_WIDTH,
            height,
            radius: PANEL_RADIUS,
        });
    }

    /// A new screen (opening, a tab, settings, an arrival) fades in behind the
    /// shape as the old one fades out. A redraw of the same screen swaps at
    /// once: rows that arrive animate themselves, and a crossfade would
    /// double the rows that moved.
    fn set_content(&mut self, content: Option<(Retained<NSView>, Mode)>) {
        self.shown = None;
        self.hide_hint();
        let old = self.content.take();
        let old_mode = old.as_ref().map(|(_, mode)| *mode);
        let redraw = content.as_ref().map(|(_, mode)| *mode) == old_mode;
        if let Some((old, _)) = old {
            if redraw {
                old.removeFromSuperview();
            } else {
                fade_away(old);
            }
        }
        let open = matches!(
            content.as_ref().map(|(_, mode)| *mode),
            Some(Mode::Open(_) | Mode::Settings)
        );
        let was_open = matches!(old_mode, Some(Mode::Open(_) | Mode::Settings));
        if open && !was_open {
            OPENING.set(Some(Instant::now() + Duration::from_secs(1)));
        }
        self.show_backdrop(open && self.palette.glass);
        let Some((new, mode)) = content else {
            return;
        };
        if mode != Mode::Closed {
            self.wings_shown = false;
        }
        new.setWantsLayer(true);
        self.clip.addSubview(&new);
        if !redraw {
            // Out of the notch when opening; a gentler settle when the panel
            // is already open and only what it shows changes.
            let from_notch = matches!(old_mode, None | Some(Mode::Closed));
            let scale = if from_notch { 0.92 } else { 0.98 };
            fade_in(&new, scale);
        }
        self.content = Some((new, mode));
    }

    /// In the Glass theme the open panel is glass below the camera line. The
    /// black shape is cut back to that line so the glass sees the desktop,
    /// not the black; the camera's own row stays black. The black below the
    /// line crossfades with the glass, so the panel is never empty on the
    /// way open nor snaps to black on the way closed.
    fn show_backdrop(&mut self, on: bool) {
        if self
            .backdrop
            .as_ref()
            .map_or(!on, |backdrop| backdrop.on == on)
        {
            return;
        }
        let backdrop = match self.backdrop.take() {
            Some(backdrop) => backdrop,
            None => self.backdrop(),
        };
        let backdrop = self.backdrop.insert(Backdrop { on, ..backdrop });
        backdrop.generation.set(token());
        let generation = backdrop.generation.get();
        let (view, mask, below) = (&backdrop.view, &backdrop.mask, &backdrop.below);

        CATransaction::begin();
        if on {
            if unsafe { view.superview() }.is_none() {
                self.clip
                    .addSubview_positioned_relativeTo(view, NSWindowOrderingMode::Below, None);
            }
            unsafe { self.shape.setMask(Some(mask)) };
            crossfade(view, 1.0, CONTENT_DELAY, CONTENT_IN);
            crossfade_layer(below, 0.0, CONTENT_DELAY, CONTENT_IN);
        } else {
            let done = {
                let (view, shape) = (view.clone(), self.shape.clone());
                let counter = backdrop.generation.clone();
                RcBlock::new(move || {
                    if counter.get() == generation {
                        view.removeFromSuperview();
                        unsafe { shape.setMask(None) };
                    }
                })
            };
            unsafe { CATransaction::setCompletionBlock(Some(&done)) };
            crossfade(view, 0.0, 0.0, CONTENT_OUT);
            crossfade_layer(below, 1.0, 0.0, CONTENT_OUT);
        }
        CATransaction::commit();
    }

    /// The glass overhangs the window on every side, so its own rim and
    /// rounded corners are never on screen: the shape's mask is the only edge.
    /// A black band covers it across the camera's row.
    fn backdrop(&self) -> Backdrop {
        let view = NSView::initWithFrame(
            NSView::alloc(self.mtm),
            rect(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
        );
        view.setWantsLayer(true);
        view.setClipsToBounds(false);
        view.setAlphaValue(0.0);
        let glass = NSGlassEffectView::initWithFrame(
            NSGlassEffectView::alloc(self.mtm),
            rect(
                -GLASS_OVERHANG,
                -GLASS_OVERHANG,
                CANVAS_WIDTH + 2.0 * GLASS_OVERHANG,
                CANVAS_HEIGHT + 2.0 * GLASS_OVERHANG,
            ),
        );
        glass.setWantsLayer(true);
        view.addSubview(&glass);
        let camera_row = rect(0.0, CANVAS_HEIGHT - self.height, CANVAS_WIDTH, self.height);
        let band = NSView::initWithFrame(NSView::alloc(self.mtm), camera_row);
        band.setWantsLayer(true);
        if let Some(layer) = band.layer() {
            layer.setBackgroundColor(Some(&rgb(0x000000)));
        }
        view.addSubview(&band);

        let mask = CALayer::new();
        mask.setFrame(rect(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT));
        let row = CALayer::new();
        row.setFrame(camera_row);
        row.setBackgroundColor(Some(&rgb(0x000000)));
        mask.addSublayer(&row);
        let below = CALayer::new();
        below.setFrame(rect(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT - self.height));
        below.setBackgroundColor(Some(&rgb(0x000000)));
        mask.addSublayer(&below);
        Backdrop {
            view,
            mask,
            below,
            on: false,
            generation: Rc::default(),
        }
    }

    /// Grows the window to fit both shapes first, springs the path, then
    /// shrinks the window to the new shape once it has settled.
    fn transition(&mut self, to: Body) {
        self.show_awake_line();
        let from = self.body;
        self.body = to;
        self.generation.set(token());
        let generation = self.generation.get();
        let idle = self.is_idle(to);

        self.place_window(Body {
            width: from.width.max(to.width),
            height: from.height.max(to.height),
            radius: to.radius,
        });
        // While a shape shrinks, the window is still the larger size; clicks
        // there belong to the app underneath, not to a panel that is closing.
        // One that stays open keeps them: the next click is meant for it.
        let closing = !self.is_open()
            && self.mode != Mode::Asking
            && (to.width < from.width || to.height < from.height);
        self.panel
            .setIgnoresMouseEvents(closing || self.ignores_mouse(idle));
        if !idle {
            without_actions(|| self.shape.setOpacity(1.0));
        }

        let reduce_motion = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        let path = self.path(to);
        CATransaction::begin();
        let done = {
            let shape = self.shape.clone();
            let counter = self.generation.clone();
            RcBlock::new(move || {
                if counter.get() != generation {
                    return;
                }
                if idle {
                    without_actions(|| shape.setOpacity(0.0));
                }
                crate::notch_settled(generation);
            })
        };
        unsafe { CATransaction::setCompletionBlock(Some(&done)) };
        if reduce_motion {
            CATransaction::setDisableActions(true);
        }
        let grow = to.width * to.height >= from.width * from.height;
        for layer in [&self.shape, &self.clip_mask] {
            if !reduce_motion {
                // An explicit animation with no start value starts from the
                // model value, which is set to the end just below: it would
                // spring from the end to the end and the shape would jump.
                // Start from what's on screen, so an interrupted spring also
                // carries on from where it is.
                let current = on_screen_path(layer);
                let spring = spring(ns_string!("path"), grow);
                unsafe {
                    spring.setFromValue(current.as_deref().map(cf_as_object));
                    spring.setToValue(Some(cf_as_object(&path)));
                }
                layer.addAnimation_forKey(&spring, Some(ns_string!("path")));
            }
            layer.setPath(Some(&path));
        }
        CATransaction::commit();
    }

    /// The window covers exactly `body` plus its ears; the canvas is shifted
    /// so its top centre stays on the notch.
    fn place_window(&self, body: Body) {
        let width = body.width + 2.0 * EAR;
        self.panel.setFrame_display(
            rect(
                self.top_center.x - width / 2.0,
                self.top_center.y - body.height,
                width,
                body.height,
            ),
            true,
        );
        self.canvas.setFrameOrigin(CGPoint::new(
            -(CANVAS_WIDTH - width) / 2.0,
            body.height - CANVAS_HEIGHT,
        ));
    }

    /// Bottom-up layer coordinates: the top edge is the canvas top, where the
    /// ears flare out into the menu bar.
    fn path(&self, body: Body) -> CFRetained<CGMutablePath> {
        let top = CANVAS_HEIGHT;
        let bottom = top - body.height;
        // Continuous corners, like the hardware notch's own: each curve
        // starts further from the corner than a circle would and eases into
        // it, so there's no visible seam where the straight edge ends.
        let e = (body.radius * CORNER_EXTENT)
            .min(body.height / 2.0)
            .min(body.width / 2.0);
        let c = e * CORNER_PULL;
        let x0 = (CANVAS_WIDTH - body.width) / 2.0;
        let x1 = x0 + body.width;
        let path = CGMutablePath::new();
        let p = Some(&*path);
        let none = std::ptr::null();
        unsafe {
            CGMutablePath::move_to_point(p, none, x0 - EAR, top);
            CGMutablePath::add_quad_curve_to_point(p, none, x0, top, x0, top - EAR);
            CGMutablePath::add_line_to_point(p, none, x0, bottom + e);
            CGMutablePath::add_curve_to_point(
                p,
                none,
                x0,
                bottom + c,
                x0 + c,
                bottom,
                x0 + e,
                bottom,
            );
            CGMutablePath::add_line_to_point(p, none, x1 - e, bottom);
            CGMutablePath::add_curve_to_point(
                p,
                none,
                x1 - c,
                bottom,
                x1,
                bottom + c,
                x1,
                bottom + e,
            );
            CGMutablePath::add_line_to_point(p, none, x1, top - EAR);
            CGMutablePath::add_quad_curve_to_point(p, none, x1, top, x1 + EAR, top);
        }
        CGMutablePath::close_subpath(p);
        path
    }

    /// Only the strip at the very top, the wings either side of the camera,
    /// opens the panel. Never the space below it, where an arrival or a
    /// closing panel was a moment ago.
    fn over_wings(&self) -> bool {
        let mouse = NSEvent::mouseLocation();
        (mouse.x - self.top_center.x).abs() <= self.notch_width / 2.0 + WING
            && mouse.y <= self.top_center.y
            && mouse.y >= self.top_center.y - self.height
    }

    fn after(&self, delay: Duration, event: Event) {
        let when = DispatchTime::try_from(delay).unwrap_or(DispatchTime::NOW);
        let _ = DispatchQueue::main().after(when, move || crate::notch_event(event));
    }

    fn show_wings(&self, visible: bool) {
        let opacity = if visible { 1.0 } else { 0.0 };
        // Out of the way quickly, before the growing shape reaches them.
        CATransaction::begin();
        CATransaction::setAnimationDuration(CONTENT_OUT);
        self.icon.setOpacity(opacity);
        if !visible {
            self.status.held.setOpacity(0.0);
        }
        for layer in self.status.all() {
            layer.setOpacity(opacity);
        }
        if !visible {
            self.stop_meter();
            self.stop_marks();
        }
        CATransaction::commit();
    }

    fn show_wing_content(&mut self, left: &Left, right: Right) {
        self.show_left(left);
        let meter = match (left, right) {
            (Left::ArtAndMeter { playing, .. }, _) => Some((Side::Left, *playing)),
            (_, Right::Meter) => Some((Side::Right, true)),
            (_, Right::Paused) => Some((Side::Right, false)),
            _ => None,
        };
        match meter {
            Some((side, playing)) => {
                self.place_meter(side);
                if playing {
                    self.start_meter();
                } else {
                    self.show_paused_meter();
                }
            }
            None => self.stop_meter(),
        }
        let before = match self.right {
            Some(Right::Claude(status)) => Some(status),
            _ => None,
        };
        match right {
            Right::Claude(status) => self.show_status(status, before),
            Right::Awake(None) => self.show_wing_text("on"),
            Right::Awake(Some(minutes)) => self.show_wing_text(&short_length(minutes)),
            Right::Command(0) => self.show_wing_text("<1m"),
            Right::Command(minutes) => self.show_wing_text(&short_length(minutes)),
            Right::Meter | Right::Paused | Right::Empty => self.hide_status(),
        }
        self.right = Some(right);
    }

    fn show_left(&self, left: &Left) {
        let contents = match left {
            Left::Art(Some(path))
            | Left::ArtAndMeter {
                art: Some(path), ..
            } => image(path),
            Left::Art(None) | Left::ArtAndMeter { art: None, .. } => None,
            Left::Claude { .. } => self.claude_glyph.clone(),
            Left::Awake => self.steaming_cup(),
            Left::Asleep => self.wing_symbol("moon.fill", "Waking you when it's done"),
            Left::Shelf(_) => self.wing_symbol("tray.full.fill", "On the shelf"),
            Left::Command => self.wing_symbol("terminal.fill", "A command is running"),
        };
        // The shelf's count, just past its tray.
        let held = &self.status.held;
        match left {
            Left::Shelf(n) => {
                let font = self.wing_font();
                let text = n.to_string();
                let right = self.icon.frame().origin.x + ICON + 5.0 + text_width(&text, &font);
                self.place_text(held, &text, &font, self.palette.secondary, right);
                held.setOpacity(1.0);
            }
            _ => held.setOpacity(0.0),
        }
        unsafe {
            self.icon
                .setContents(contents.as_deref().map(|i| i.as_ref()))
        };
        self.icon.setBackgroundColor(Some(&rgb(ART_PLACEHOLDER)));
        unsafe { self.icon.setContentsGravity(kCAGravityResizeAspectFill) };
        // A clay ring while it needs you; otherwise a hairline, so dark art
        // doesn't vanish into the black. The cup is a glyph, not a picture:
        // no tile behind it.
        if matches!(
            left,
            Left::Awake | Left::Asleep | Left::Shelf(_) | Left::Command
        ) {
            self.icon.setBackgroundColor(None);
            self.icon.setBorderWidth(0.0);
            unsafe { self.icon.setContentsGravity(kCAGravityResizeAspect) };
        } else if matches!(left, Left::Claude { needs_you: true }) {
            self.icon.setBorderWidth(1.5);
            self.icon.setBorderColor(Some(&rgb(self.palette.waiting)));
        } else {
            self.icon.setBorderWidth(0.5);
            self.icon.setBorderColor(Some(&cg(HAIRLINE)));
        }
        self.icon.setOpacity(1.0);
    }

    /// Keep awake's cup for the left wing, in the wing's own white: steaming
    /// on macOS 14 and later, a filled cup before.
    fn steaming_cup(&self) -> Option<Retained<NSImage>> {
        let name = if symbol_exists("cup.and.heat.waves.fill") {
            "cup.and.heat.waves.fill"
        } else {
            "cup.and.saucer.fill"
        };
        self.wing_symbol(name, "Keeping awake")
    }

    fn wing_symbol(&self, name: &str, description: &str) -> Option<Retained<NSImage>> {
        let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(name),
            Some(&NSString::from_str(description)),
        )?;
        let color = NSImageSymbolConfiguration::configurationWithHierarchicalColor(&ns_color(
            self.palette.primary,
        ));
        symbol.imageWithSymbolConfiguration(&color)
    }

    /// Alone in the right wing, in the quiet colour: keep awake's minutes
    /// left, or how long a command has run.
    fn show_wing_text(&self, text: &str) {
        self.hide_status();
        let count = &self.status.count;
        self.place_text(
            count,
            text,
            &self.wing_font(),
            self.palette.secondary,
            self.right_edge - INSET,
        );
        count.setOpacity(1.0);
    }

    /// Laid out from the right wing's outer edge inward: the word, its
    /// count, then its mark. With some waiting and some working, the two
    /// counts sit side by side, waiting first, and the words go.
    fn show_status(&self, status: Status, before: Option<Status>) {
        let s = &self.status;
        let p = self.palette;
        let reduce_motion = reduce_motion();
        let font = self.wing_font();
        let mut shown: Vec<&CALayer> = Vec::new();
        let mut x = self.right_edge - INSET;
        let pair = status.waiting > 0 && status.working > 0;
        if pair {
            x = self.place_text(
                &s.second,
                &status.working.to_string(),
                &font,
                p.working_text,
                x,
            );
            shown.push(&s.second);
            x = self.place_mark(&s.ring, DOT, x - MARK_GAP);
            shown.push(&s.ring);
            x -= PAIR_GAP;
            x = self.place_text(
                &s.count,
                &status.waiting.to_string(),
                &font,
                p.waiting_text,
                x,
            );
            shown.push(&s.count);
            self.place_mark(&s.dot, DOT, x - MARK_GAP);
            self.place_mark(&s.halo, DOT, x - MARK_GAP);
            shown.push(&s.dot);
        } else {
            let (n, word, color, mark, size): (usize, &str, u32, &CALayer, CGFloat) =
                if status.waiting > 0 {
                    (status.waiting, " waiting", p.waiting_text, &s.dot, DOT)
                } else if status.working > 0 {
                    (status.working, " working", p.working_text, &s.ring, DOT)
                } else {
                    (status.done, " done", p.done, &s.check, CHECK)
                };
            let count = n.to_string();
            let whole = text_width(&count, &font) + text_width(word, &font) + MARK_GAP + size;
            // The words go when they'd run under the camera: "12 working".
            if whole <= WING - INSET {
                x = self.place_text(&s.word, word, &font, color, x);
                shown.push(&s.word);
            }
            x = self.place_text(&s.count, &count, &font, color, x);
            shown.push(&s.count);
            self.place_mark(mark, size, x - MARK_GAP);
            if status.waiting > 0 {
                self.place_mark(&s.halo, DOT, x - MARK_GAP);
            }
            shown.push(mark);
        }

        for layer in s.all() {
            let on = shown.iter().any(|l| std::ptr::eq(*l, layer));
            if layer.opacity() != if on { 1.0 } else { 0.0 } && !std::ptr::eq(layer, &*s.halo) {
                layer.setOpacity(if on { 1.0 } else { 0.0 });
            }
        }

        let waiting = status.waiting > 0;
        let working = status.working > 0;
        let done = !waiting && !working && status.done > 0;
        s.dot.setBackgroundColor(Some(&rgb(p.waiting)));
        s.halo.setBackgroundColor(Some(&rgb(p.waiting)));
        s.ring.setBorderColor(Some(&cg(Fill {
            rgb: p.working,
            alpha: 0.28,
        })));
        s.arc.setStrokeColor(Some(&rgb(p.working)));
        s.check.setStrokeColor(Some(&rgb(p.done)));
        if reduce_motion {
            s.arc.setStrokeEnd(1.0);
            self.stop_marks();
            return;
        }
        s.arc.setStrokeEnd(0.25);
        if waiting {
            pulse(&s.halo);
        } else {
            s.halo.removeAllAnimations();
        }
        if working {
            spin(&s.ring);
        } else {
            s.ring.removeAllAnimations();
        }
        let was_done = before.is_some_and(|b| b.waiting + b.working == 0 && b.done > 0);
        if done && !was_done {
            draw_on(&s.check);
        }
        // A count that changes in place rolls, the old number out and the
        // new one in, like an odometer.
        if let Some(before) = before {
            let first = |st: Status| {
                if st.waiting > 0 {
                    st.waiting
                } else if st.working > 0 {
                    st.working
                } else {
                    st.done
                }
            };
            let same_kind = (before.waiting > 0) == waiting
                && (before.working > 0) == working
                && (before.done > 0 && !waiting && !working) == done;
            if same_kind {
                roll(&s.count, first(before), first(status));
                if pair {
                    roll(&s.second, before.working, status.working);
                }
            }
        }
    }

    fn hide_status(&self) {
        for layer in self.status.all() {
            layer.setOpacity(0.0);
        }
        self.stop_marks();
    }

    fn stop_marks(&self) {
        self.status.halo.removeAllAnimations();
        self.status.ring.removeAllAnimations();
    }

    /// Sets the text and puts its right end at `right`; returns its left end.
    fn place_text(
        &self,
        layer: &CATextLayer,
        text: &str,
        font: &NSFont,
        color: u32,
        right: CGFloat,
    ) -> CGFloat {
        let width = text_width(text, font);
        set_font(layer, font);
        unsafe { layer.setString(Some(NSString::from_str(text).as_ref())) };
        layer.setForegroundColor(Some(&rgb(color)));
        let height = 14.0;
        layer.setFrame(rect(
            right - width,
            self.mid_y - height / 2.0,
            width,
            height,
        ));
        right - width
    }

    /// Puts a square mark's right edge at `right`; returns its left edge.
    fn place_mark(&self, layer: &CALayer, size: CGFloat, right: CGFloat) -> CGFloat {
        layer.setFrame(rect(right - size, self.mid_y - size / 2.0, size, size));
        right - size
    }

    /// Tabular figures, so a count changing from 1 to 2 nudges nothing.
    fn wing_font(&self) -> Retained<NSFont> {
        let weight = unsafe { NSFontWeightSemibold };
        if self.palette.mono {
            NSFont::monospacedSystemFontOfSize_weight(LABEL_SIZE, weight)
        } else {
            NSFont::monospacedDigitSystemFontOfSize_weight(LABEL_SIZE, weight)
        }
    }

    /// Beside the art on the left while Claude has the right wing; against
    /// the right wing's outer edge otherwise.
    fn place_meter(&self, side: Side) {
        let width = 4.0 * BAR_WIDTH + 3.0 * BAR_GAP;
        let x = match side {
            Side::Left => self.left_edge + INSET + ICON + ART_GAP,
            Side::Right => self.right_edge - INSET - width,
        };
        // Bounds and position, not frame: a bar's scale may be animating.
        for (i, bar) in self.bars.iter().enumerate() {
            bar.setBounds(rect(0.0, 0.0, BAR_WIDTH, BAR_HEIGHT));
            bar.setPosition(CGPoint::new(
                x + i as CGFloat * (BAR_WIDTH + BAR_GAP) + BAR_WIDTH / 2.0,
                self.mid_y - BAR_HEIGHT / 2.0,
            ));
            bar.setBackgroundColor(Some(&rgb(self.palette.primary)));
        }
    }

    /// Decorative: reading Spotify's real audio needs a Core Audio tap and
    /// a permission. Runs in the render server, so Peal does no work per frame.
    fn start_meter(&self) {
        for bar in &self.bars {
            without_actions(|| bar.setTransform(CATransform3D::new_scale(1.0, 1.0, 1.0)));
        }
        let ease =
            CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionEaseInEaseOut });
        for (bar, duration) in self.bars.iter().zip([0.42, 0.55, 0.38, 0.5]) {
            bar.setOpacity(1.0);
            if unsafe { bar.animationForKey(ns_string!("pulse")) }.is_some() {
                continue;
            }
            let pulse =
                CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.scale.y")));
            unsafe {
                pulse.setFromValue(Some(NSNumber::new_f64(0.3).as_ref()));
                pulse.setToValue(Some(NSNumber::new_f64(1.0).as_ref()));
            }
            pulse.setDuration(duration);
            pulse.setAutoreverses(true);
            pulse.setRepeatCount(f32::INFINITY);
            pulse.setTimingFunction(Some(&ease));
            bar.addAnimation_forKey(&pulse, Some(ns_string!("pulse")));
        }
    }

    /// The meter, still and dimmed: the track is paused, not gone.
    fn show_paused_meter(&self) {
        for (bar, scale) in self.bars.iter().zip([0.45, 0.7, 0.55, 0.35]) {
            bar.removeAllAnimations();
            without_actions(|| {
                bar.setTransform(CATransform3D::new_scale(1.0, scale, 1.0));
                bar.setOpacity(0.4);
            });
        }
    }

    fn stop_meter(&self) {
        for bar in &self.bars {
            bar.removeAllAnimations();
            bar.setOpacity(0.0);
        }
    }

    fn arrival_view(
        &mut self,
        body: Body,
        title: &str,
        line: &str,
        urgent: bool,
        picture: Option<&NSImage>,
        hold: Duration,
    ) -> Retained<NSView> {
        let p = self.palette;
        let view = self.blank_canvas();
        let x0 = (CANVAS_WIDTH - body.width) / 2.0;
        let top = CANVAS_HEIGHT - self.height - 6.0;
        view.addSubview(&self.image_view(picture, rect(x0 + 16.0, top - 38.0, 34.0, 34.0), 8.0));
        let (x, w) = (x0 + 60.0, body.width - 76.0);
        view.addSubview(&self.label(
            title,
            13.0,
            Weight::Bold,
            if urgent { p.waiting_text } else { p.primary },
            rect(x, top - 19.0, w, 17.0),
        ));
        view.addSubview(&self.label(
            line,
            12.0,
            Weight::Regular,
            p.secondary,
            rect(x, top - 37.0, w, 16.0),
        ));
        view.addSubview(&self.countdown_line(body, hold, hold));
        view
    }

    /// The toast's timer: a straight line on the bottom edge, from corner to
    /// corner. It sits inside the shape's mask, so the rounded corners cut
    /// its ends off rather than bending it. It runs out from the right.
    fn countdown_line(&mut self, body: Body, left: Duration, of: Duration) -> Retained<NSView> {
        let x0 = (CANVAS_WIDTH - body.width) / 2.0;
        let bottom = CANVAS_HEIGHT - body.height;
        let view = NSView::initWithFrame(
            NSView::alloc(self.mtm),
            rect(x0, bottom, body.width, COUNTDOWN_HEIGHT),
        );
        let bar = CALayer::new();
        bar.setBackgroundColor(Some(&cg(Fill {
            rgb: self.palette.primary,
            alpha: 0.45,
        })));
        bar.setAnchorPoint(CGPoint::new(0.0, 0.5));
        bar.setFrame(rect(0.0, 0.0, body.width, COUNTDOWN_HEIGHT));
        let run_down =
            CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.scale.x")));
        unsafe {
            let share = left.as_secs_f64() / of.as_secs_f64();
            run_down.setFromValue(Some(NSNumber::new_f64(share).as_ref()));
            run_down.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
            run_down.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
                kCAMediaTimingFunctionLinear,
            )));
        }
        run_down.setDuration(left.as_secs_f64());
        bar.setTransform(CATransform3D::new_scale(0.0, 1.0, 1.0));
        bar.addAnimation_forKey(&run_down, Some(ns_string!("countdown")));
        // AppKit owns a view's own layer, so the bar is a sublayer it leaves
        // alone.
        let root = CALayer::new();
        view.setLayer(Some(&root));
        view.setWantsLayer(true);
        root.addSublayer(&bar);
        self.countdown = Some(bar);
        view
    }

    /// Two rows on top, the camera row's status and tools, then places and
    /// modes; one drawer under them; then the tab. `arrived` names the rows
    /// that are new while the panel is open; they slide in, since an arrival
    /// can't drop down over an open panel. `opening` lands every row in
    /// turn, a beat apart.
    fn panel_view(
        &mut self,
        view: &PanelView,
        arrived: &[&str],
        opening: bool,
    ) -> (Retained<NSView>, CGFloat) {
        let content = self.blank_canvas();
        let left = EAR + 14.0;
        let width = PANEL_WIDTH - 28.0;
        self.toolbar(&content, left, width, view);
        let mut y = self.tab_row(
            &content,
            view,
            left,
            width,
            CANVAS_HEIGHT - self.height - 2.0,
        );
        y = match view.drawer {
            Some(Drawer::Usage) => match &view.usage {
                Some(usage) => self.usage_strip(&content, usage, left, width, y),
                None => y,
            },
            Some(Drawer::Awake) => self.awake_drawer(&content, left, width, y),
            Some(Drawer::Wake) => self.wake_drawer(&content, view, left, width, y),
            Some(Drawer::New) => self.new_form(&content, left, width, y),
            None => y,
        };

        self.elapsed = None;
        self.drawn_rows.clear();
        self.too_long.clear();
        let read: Vec<(String, CGFloat)> = std::mem::take(&mut self.scrolled)
            .into_iter()
            .map(|(key, scroll)| (key, from_top(&scroll)))
            .collect();
        y = match view.tab {
            Tab::Sessions => {
                let (y, too_long, scrolled, drawn) =
                    self.sessions_tab(&content, view, arrived, opening, left, width, y, &read);
                self.too_long = too_long;
                self.scrolled = scrolled;
                self.drawn_rows = drawn;
                y
            }
            Tab::Music => self.music_tab(&content, view.music.as_ref(), left, width, y),
            Tab::Shelf => self.shelf_tab(&content, left, width, y),
        };
        (content, CANVAS_HEIGHT - y + 6.0)
    }

    /// The shelf as tiles: those in transit, then the pinned ones, which
    /// stay until removed. Empty, a dashed outline says what it's for.
    fn shelf_tab(
        &mut self,
        content: &NSView,
        left: CGFloat,
        width: CGFloat,
        y: CGFloat,
    ) -> CGFloat {
        const CARD: CGFloat = 120.0;
        const PICTURE: CGFloat = 72.0;
        const NAME: CGFloat = 19.0;
        let p = self.palette;
        if self.shelf.prune() {
            self.shelf.save();
            self.drop_thumbs();
        }
        let mut y = y;
        if self.drop_hover {
            let full = !self.shelf.has_room();
            let text = if full {
                "The shelf is full: use or remove an item first"
            } else {
                "Drop to hold it here"
            };
            y -= SHELF_ROW;
            content.addSubview(&self.drop_slot(text, rect(left, y, width, SHELF_ROW)));
            y -= 8.0;
        }
        if self.shelf.is_empty() && !self.drop_hover {
            let height = 100.0;
            let outline = self.dashed(
                rect(left, y - height, width, height),
                p.row_radius,
                p.done,
                true,
            );
            let title = self.label(
                "Drop files on the notch",
                13.5,
                Weight::Semibold,
                p.primary,
                rect(0.0, height - 22.0 - 18.0, width, 18.0),
            );
            title.setAlignment(NSTextAlignment::Center);
            outline.addSubview(&title);
            let note = NSTextField::wrappingLabelWithString(
                ns_string!(
                    "They wait here while you switch apps or Spaces. Drag one out and it's gone once it lands; right-click to pin it."
                ),
                self.mtm,
            );
            note.setFont(Some(&self.font(11.5, Weight::Regular)));
            note.setTextColor(Some(&ns_color(p.secondary)));
            note.setAlignment(NSTextAlignment::Center);
            note.setFrame(rect(60.0, 22.0, width - 120.0, 30.0));
            outline.addSubview(&note);
            content.addSubview(&outline);
            return y - height - 8.0;
        }
        let transit: Vec<shelf::Item> = self.shelf.transit().cloned().collect();
        let pinned: Vec<shelf::Item> = self.shelf.pinned().cloned().collect();
        let in_transit = format!(
            "In transit · {} of {} · each goes once it lands",
            transit.len(),
            self.shelf.in_transit_max()
        );
        let per_row = ((width + 8.0) / (CARD + 8.0)).floor().max(1.0) as usize;
        let gap = if per_row > 1 {
            (width - per_row as CGFloat * CARD) / (per_row - 1) as CGFloat
        } else {
            0.0
        };
        for (heading, items) in [
            (in_transit.as_str(), transit),
            ("Pinned · stay until you remove them", pinned),
        ] {
            if items.is_empty() {
                continue;
            }
            y -= 16.0;
            content.addSubview(&self.heading(heading, rect(left + 4.0, y, width - 8.0, 14.0)));
            y -= 6.0;
            for line in items.chunks(per_row) {
                y -= PICTURE + NAME;
                for (i, item) in line.iter().enumerate() {
                    let x = left + i as CGFloat * (CARD + gap);
                    content.addSubview(&self.shelf_card(item, rect(x, y, CARD, PICTURE + NAME)));
                }
                y -= 8.0;
            }
            y -= 4.0;
        }
        y
    }

    /// A shelf item as a tile: its picture, or Finder's icon for it, and
    /// its name. Remove and Copy on hover; the rest on right-click.
    fn shelf_card(&self, item: &shelf::Item, frame: CGRect) -> Retained<NSView> {
        let p = self.palette;
        let card = self.shelf_item(item, frame);
        let (w, h) = (frame.size.width, frame.size.height);
        let lit = self.box_view(rect(0.0, 0.0, w, h), p.hover, FLAT_RADIUS.min(p.row_radius));
        lit.setHidden(true);
        let _: () = unsafe { msg_send![&*lit, setIdentifier: ns_string!("hover")] };
        card.addSubview(&lit);
        let picture = rect(4.0, 20.0, w - 8.0, h - 24.0);
        let radius = FLAT_RADIUS.min(p.row_radius);
        let thumb = if shelf::is_picture(&item.path) {
            self.image_view(Some(&self.thumbnail(item)), picture, radius)
        } else {
            let well = self.card(picture);
            if let Some(layer) = well.layer() {
                layer.setCornerRadius(radius);
            }
            card.addSubview(&well);
            let icon = self.image_view(
                Some(&self.thumbnail(item)),
                rect(
                    (w - 44.0) / 2.0,
                    20.0 + (picture.size.height - 44.0) / 2.0,
                    44.0,
                    44.0,
                ),
                0.0,
            );
            if let Some(layer) = icon.layer() {
                layer.setBackgroundColor(None);
                layer.setBorderWidth(0.0);
            }
            icon
        };
        card.addSubview(&thumb);
        let name = item
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let label = self.label(
            &name,
            11.0,
            Weight::Regular,
            p.secondary,
            rect(2.0, 2.0, w - 4.0, 15.0),
        );
        label.setAlignment(NSTextAlignment::Center);
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        card.addSubview(&label);
        self.hint(
            &card,
            &format!(
                "{} · {}. Drag it out to use it; right-click to pin, copy or show it.",
                name,
                shelf::describe(&item.path)
            ),
        );
        let remove = self.item_button(&card, "xmark", "Remove", sel!(removeItem:));
        remove.setFrame(rect(6.0, h - 6.0 - 20.0, 20.0, 20.0));
        let copy = button(
            self.mtm,
            &card,
            sel!(copyItem:),
            rect(w - 6.0 - 46.0, 19.0 + 6.0, 46.0, 20.0),
        );
        copy.setTitle(ns_string!("Copy"));
        copy.setBordered(false);
        copy.setWantsLayer(true);
        copy.setFont(Some(&self.font(11.0, Weight::Semibold)));
        copy.setContentTintColor(Some(&ns_color(p.primary)));
        for (button, radius) in [(&remove, 10.0), (&copy, 6.0)] {
            if let Some(layer) = button.layer() {
                layer.setBackgroundColor(Some(&cg(HINT_FILL)));
                layer.setCornerRadius(radius);
            }
            button.setHidden(true);
            let _: () = unsafe { msg_send![&**button, setIdentifier: ns_string!("hover")] };
            card.addSubview(button);
        }
        card.addTrackingArea(&hover_area(&card));
        Retained::into_super(card)
    }

    /// An item in the sliver: its picture, with remove and copy on hover.
    fn shelf_tile(&self, item: &shelf::Item, frame: CGRect) -> Retained<NSView> {
        let p = self.palette;
        let tile = self.shelf_item(item, frame);
        self.fill_view(&tile, p.row, 9.0);
        if let Some(layer) = tile.layer() {
            layer.setBorderWidth(1.0);
            layer.setBorderColor(Some(&cg(p.border)));
        }
        let thumb = self.image_view(
            Some(&self.thumbnail(item)),
            rect(6.0, 6.0, TILE_WIDTH - 12.0, TILE_HEIGHT - 12.0),
            5.0,
        );
        if !shelf::is_picture(&item.path)
            && let Some(layer) = thumb.layer()
        {
            layer.setBackgroundColor(None);
            layer.setBorderWidth(0.0);
        }
        tile.addSubview(&thumb);
        let name = item
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.name(&thumb, &name);
        self.hint(
            &tile,
            &format!(
                "{}. Drag it out to use it; right-click to pin it or copy its path.",
                home_relative(&item.path.to_string_lossy())
            ),
        );
        for (symbol, description, action, x) in [
            ("xmark", "Remove", sel!(removeItem:), 3.0),
            ("doc.on.doc", "Copy", sel!(copyItem:), TILE_WIDTH - 21.0),
        ] {
            let button = self.item_button(&tile, symbol, description, action);
            button.setFrame(rect(x, TILE_HEIGHT - 21.0, 18.0, 18.0));
            if let Some(layer) = button.layer() {
                layer.setBackgroundColor(Some(&cg(HINT_FILL)));
                layer.setCornerRadius(9.0);
            }
            button.setHidden(true);
            let _: () = unsafe { msg_send![&*button, setIdentifier: ns_string!("hover")] };
            tile.addSubview(&button);
        }
        tile.addTrackingArea(&hover_area(&tile));
        Retained::into_super(tile)
    }

    fn shelf_item(&self, item: &shelf::Item, frame: CGRect) -> Retained<ShelfItem> {
        let view: Retained<ShelfItem> =
            unsafe { msg_send![ShelfItem::alloc(self.mtm), initWithFrame: frame] };
        let mut flags = String::new();
        if item.pinned {
            flags.push('p');
        }
        if (item.pinned && self.shelf.has_room()) || (!item.pinned && self.shelf.can_pin()) {
            flags.push('t');
        }
        let mark = format!("{}\u{1f}{flags}\u{1f}{}", item.id, item.path.display());
        let _: () = unsafe { msg_send![&*view, setIdentifier: &*NSString::from_str(&mark)] };
        view
    }

    /// A button aimed at the item it sits on.
    fn item_button(
        &self,
        item: &ShelfItem,
        symbol: &str,
        description: &str,
        action: Sel,
    ) -> Retained<PealButton> {
        let button = button(self.mtm, item, action, CGRect::ZERO);
        button.setTitle(ns_string!(""));
        button.setBordered(false);
        button.setWantsLayer(true);
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(symbol),
            Some(&NSString::from_str(description)),
        );
        if let Some(image) = &image {
            let config =
                NSImageSymbolConfiguration::configurationWithPointSize_weight(10.0, unsafe {
                    NSFontWeightSemibold
                });
            button.setImage(image.imageWithSymbolConfiguration(&config).as_deref());
        }
        button.setContentTintColor(Some(&ns_color(self.palette.primary)));
        self.name(&button, description);
        button
    }

    /// Where a drag can be dropped: an outline, lit while the drag is over.
    fn drop_slot(&self, text: &str, frame: CGRect) -> Retained<NSView> {
        let p = self.palette;
        let slot = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
        slot.setWantsLayer(true);
        if let Some(layer) = slot.layer() {
            layer.setCornerRadius(9.0);
            layer.setBorderWidth(2.0);
            layer.setBorderColor(Some(&rgb(p.primary)));
            layer.setBackgroundColor(Some(&cg(p.raised)));
        }
        let label = self.label(
            text,
            11.0,
            Weight::Semibold,
            p.primary,
            rect(
                0.0,
                (frame.size.height - 15.0) / 2.0,
                frame.size.width,
                15.0,
            ),
        );
        label.setAlignment(NSTextAlignment::Center);
        slot.addSubview(&label);
        slot
    }

    /// Whole pictures, so only for what is still on the shelf.
    fn drop_thumbs(&self) {
        self.thumbs
            .borrow_mut()
            .retain(|id, _| self.shelf.get(*id).is_some());
    }

    /// A picture as itself, anything else as Finder shows it.
    fn thumbnail(&self, item: &shelf::Item) -> Retained<NSImage> {
        if let Some(image) = self.thumbs.borrow().get(&item.id) {
            return image.clone();
        }
        let path = NSString::from_str(&item.path.to_string_lossy());
        let image = shelf::is_picture(&item.path)
            .then(|| NSImage::initWithContentsOfFile(NSImage::alloc(), &path))
            .flatten()
            .unwrap_or_else(|| NSWorkspace::sharedWorkspace().iconForFile(&path));
        self.thumbs.borrow_mut().insert(item.id, image.clone());
        image
    }

    /// A section heading.
    fn heading(&self, text: &str, frame: CGRect) -> Retained<NSTextField> {
        self.label(
            text,
            HEADING_SIZE,
            Weight::Semibold,
            self.palette.secondary,
            frame,
        )
    }

    /// `size`, or a little less when the text won't fit, as in Terminal's
    /// wider type.
    fn fitting(&self, text: &str, size: CGFloat, room: CGFloat) -> CGFloat {
        if text_width(text, &self.font(size, Weight::Regular)) + 6.0 > room {
            size - 1.5
        } else {
            size
        }
    }

    fn heading_width(&self, text: &str) -> CGFloat {
        text_width(text, &self.font(HEADING_SIZE, Weight::Semibold)) + 6.0
    }

    /// The camera row, either side of the camera: the counts the right wing
    /// showed on the left; usage, keep awake, settings and close on the right.
    fn toolbar(&self, content: &NSView, left: CGFloat, width: CGFloat, view: &PanelView) {
        let p = self.palette;
        let y = CANVAS_HEIGHT - self.height + (self.height - 26.0) / 2.0;
        let icon = |x: CGFloat, symbol: &str, name: &str, action: Sel, on: bool, hint: &str| {
            let frame = rect(x, y, 28.0, 26.0);
            let holder = if on {
                self.box_view(frame, p.raised, 7.0)
            } else {
                let view = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
                view.setWantsLayer(true);
                view
            };
            let button = self.symbol_button(
                symbol,
                name,
                action,
                if on { p.primary } else { p.secondary },
                rect(0.0, 0.0, 28.0, 26.0),
            );
            rounded(&button, 7.0);
            self.hint(&button, hint);
            holder.addSubview(&button);
            content.addSubview(&holder);
            holder
        };
        let mut x = left + width - 28.0;
        icon(
            x,
            "chevron.up",
            "Close Peal",
            sel!(close:),
            false,
            "Close the panel. Nothing waiting is answered or denied.",
        );
        x -= 30.0;
        let update = self.update.is_some();
        let gear = icon(
            x,
            "gearshape",
            if update {
                "Settings, update ready"
            } else {
                "Settings"
            },
            sel!(showSettings:),
            false,
            if update {
                "Settings. A new version of Peal is ready: it's under About."
            } else {
                "Settings: sources, look, sounds, Guard and shortcuts."
            },
        );
        if update {
            gear.addSubview(&self.box_view(rect(19.0, 17.0, 6.0, 6.0), QUESTION, 3.0));
        }
        x -= 30.0;
        let awake = self.panel_model.awake.as_ref();
        // Steaming while it keeps the Mac awake. Heat waves need macOS 14;
        // before that, a filled cup.
        let hot = awake.is_some();
        let symbol = if hot && symbol_exists("cup.and.heat.waves.fill") {
            "cup.and.heat.waves.fill"
        } else if hot {
            "cup.and.saucer.fill"
        } else {
            "cup.and.saucer"
        };
        let cup_hint = format!(
            "{}. Click for how long, and what happens with the lid closed.",
            panel_view::awake_tooltip(awake)
        );
        icon(
            x,
            symbol,
            "Keep awake",
            sel!(awakeMenu:),
            hot || view.drawer == Some(Drawer::Awake),
            &cup_hint,
        );
        if let Some(usage) = &view.usage {
            x -= 30.0;
            let frame = rect(x, y, 28.0, 26.0);
            let gauge = if view.drawer == Some(Drawer::Usage) {
                self.box_view(frame, p.raised, 7.0)
            } else {
                let view = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
                view.setWantsLayer(true);
                view
            };
            gauge.addSubview(&self.dial(usage, 2.2, 1.6, false, rect(5.0, 4.0, 18.0, 18.0)));
            let button = self.new_button("", sel!(usageMenu:), rect(0.0, 0.0, 28.0, 26.0));
            button.setTransparent(true);
            button.setContentTintColor(Some(&ns_color(p.secondary)));
            rounded(&button, 7.0);
            self.name(&button, "Usage");
            self.hint(
                &button,
                &format!(
                    "{}. The ring is this session's limit, the hand the week's. Click for both.",
                    usage.tooltip
                ),
            );
            gauge.addSubview(&button);
            content.addSubview(&gauge);
        }

        let count = |state| {
            self.panel_model
                .sessions
                .iter()
                .filter(|s| s.state == state && !s.command)
                .count()
        };
        let counts = [
            (
                count(SessionState::Waiting),
                "waiting",
                Tone::Clay,
                p.waiting_text,
                "Sessions waiting on you: a request, a question or a plan.",
            ),
            (
                count(SessionState::Working),
                "working",
                Tone::Green,
                p.working_text,
                "Sessions in a turn right now.",
            ),
        ];
        let font = self.font(LABEL_SIZE, Weight::Semibold);
        let camera = CANVAS_WIDTH / 2.0 - self.notch_width / 2.0 - 8.0;
        let mut x = left + 4.0;
        let mid = CANVAS_HEIGHT - self.height / 2.0;
        for (n, word, tone, color, hint) in counts.into_iter().filter(|(n, ..)| *n > 0) {
            let text = format!("{n} {word}");
            let text_w = text_width(&text, &font);
            if x + DOT + MARK_GAP + text_w > camera {
                break;
            }
            content.addSubview(&self.mark_view(tone, rect(x, mid - DOT / 2.0, DOT, DOT)));
            let label = self.label(
                &text,
                LABEL_SIZE,
                Weight::Semibold,
                color,
                rect(x + DOT + MARK_GAP - 1.0, mid - 7.0, text_w + 6.0, 14.0),
            );
            self.hint(&label, hint);
            content.addSubview(&label);
            x += DOT + MARK_GAP + text_w + 2.0 * PAIR_GAP;
        }
    }

    /// Places, then + New, then on the right a chip for each mode that's on:
    /// wake me and keep awake. Returns where the drawer starts.
    fn tab_row(
        &self,
        content: &NSView,
        view: &PanelView,
        left: CGFloat,
        width: CGFloat,
        top: CGFloat,
    ) -> CGFloat {
        let p = self.palette;
        let y = top - 29.0;
        let live = self
            .panel_model
            .sessions
            .iter()
            .filter(|s| s.state != SessionState::Finished)
            .count();
        let shelved = self.shelf.transit().count() + self.shelf.pinned().count();
        let playing = view.music.as_ref().is_some_and(|m| m.playing);
        let mut tabs = vec![
            (
                "Sessions",
                sel!(showSessions:),
                Tab::Sessions,
                (live > 0).then_some(live),
                false,
                "Every Claude Code session on this Mac, grouped by what it needs from you.",
            ),
            (
                "Shelf",
                sel!(showShelf:),
                Tab::Shelf,
                (shelved > 0).then_some(shelved),
                false,
                "Files you dropped on the notch, held while you switch apps or Spaces.",
            ),
        ];
        if self.config.spotify.enabled {
            tabs.push((
                "Music",
                sel!(showMusic:),
                Tab::Music,
                None,
                playing,
                "What Spotify is playing, with its controls.",
            ));
        }
        let mut x = left;
        for (title, action, tab, count, meter, hint) in tabs {
            let item = self.tab(
                title,
                action,
                view.tab == tab,
                count,
                meter,
                CGPoint::new(x, y),
            );
            self.hint(&item, hint);
            x += item.frame().size.width + 4.0;
            content.addSubview(&item);
        }
        let new_on = view.drawer == Some(Drawer::New);
        let font = self.font(12.0, Weight::Semibold);
        let new_w = 10.0 + 11.0 + 4.0 + text_width("New", &font) + 10.0;
        let new = self.dashed(
            rect(x + 2.0, y, new_w, 28.0),
            14.0,
            if new_on { p.secondary } else { p.done },
            !new_on,
        );
        let plus = self.symbol_button(
            "plus",
            "New session",
            sel!(showNew:),
            if new_on { p.primary } else { p.secondary },
            rect(0.0, 0.0, new_w, 28.0),
        );
        rounded(&plus, 14.0);
        plus.setTitle(ns_string!("New"));
        plus.setFont(Some(&font));
        plus.setImagePosition(NSCellImagePosition::ImageLeading);
        plus.setImageHugsTitle(true);
        let shortcut = crate::hotkey::display(&self.config.shortcuts.new_session);
        self.hint(
            &plus,
            &if shortcut.is_empty() {
                "Start a Claude Code session from here.".to_string()
            } else {
                format!(
                    "Start a Claude Code session from here. {shortcut} opens this from anywhere."
                )
            },
        );
        new.addSubview(&plus);
        content.addSubview(&new);

        let mut right = left + width;
        if let Some(awake) = &self.panel_model.awake {
            let chip = self.chip(
                "cup.and.saucer.fill",
                &panel_view::awake_chip(awake),
                sel!(awakeMenu:),
                view.drawer == Some(Drawer::Awake),
                right,
                y + 1.0,
            );
            self.hint(
                &chip,
                &format!(
                    "{}. Click to change it.",
                    panel_view::awake_tooltip(Some(awake))
                ),
            );
            let power = self.panel_model.power;
            if power.on_battery && power.percent.is_some_and(|percent| percent < 10) {
                self.clay(&chip);
            }
            right = chip.frame().origin.x - 6.0;
            content.addSubview(&chip);
        }
        let wake = match (&view.wake, self.picking_wake()) {
            (Some((name, 0)), _) => Some(name.clone()),
            (Some((name, held)), _) => Some(format!("{name} · {held} held")),
            (None, true) => Some("Pick a session".to_string()),
            (None, false) => None,
        };
        if let Some(text) = wake {
            let chip = self.chip(
                "moon.fill",
                &text,
                sel!(wakeDrawer:),
                view.drawer == Some(Drawer::Wake),
                right,
                y + 1.0,
            );
            self.hint(
                &chip,
                "Wake me: only this session's news comes through until it's done. Click to stop it.",
            );
            content.addSubview(&chip);
        }
        top - 30.0 - 8.0
    }

    /// A chip that's running out: battery under 10% while kept awake.
    fn clay(&self, chip: &NSView) {
        let p = self.palette;
        if let Some(layer) = chip.layer() {
            layer.setBorderWidth(1.0);
            layer.setBorderColor(Some(&rgb(p.waiting)));
        }
        for sub in chip.subviews() {
            if let Ok(button) = sub.downcast::<NSButton>() {
                button.setContentTintColor(Some(&ns_color(p.waiting_text)));
            }
        }
    }

    /// A mode that's on, as a small chip ending at `right`: its symbol and
    /// how it stands. A click opens its drawer.
    fn chip(
        &self,
        symbol: &str,
        text: &str,
        action: Sel,
        on: bool,
        right: CGFloat,
        y: CGFloat,
    ) -> Retained<NSView> {
        let p = self.palette;
        let font = self.font(11.5, Weight::Semibold);
        let natural = 9.0 + 13.0 + 5.0 + text_width(text, &font) + 9.0;
        let width = natural.min(180.0);
        // A name cut short would run to the chip's edge.
        let inset = if natural > width { 8.0 } else { 0.0 };
        let frame = rect(right - width, y, width, 26.0);
        let chip = self.box_view(frame, if on { p.raised } else { p.row }, 13.0);
        if on && let Some(layer) = chip.layer() {
            layer.setBorderWidth(1.0);
            layer.setBorderColor(Some(&rgb(p.done)));
        }
        let button = self.symbol_button(
            symbol,
            text,
            action,
            p.primary,
            rect(inset, 0.0, width - 2.0 * inset, 26.0),
        );
        rounded(&button, 13.0);
        button.setTitle(&NSString::from_str(text));
        button.setFont(Some(&font));
        button.setImagePosition(NSCellImagePosition::ImageLeading);
        button.setImageHugsTitle(true);
        if let Some(cell) = button.cell() {
            cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        }
        chip.addSubview(&button);
        chip
    }

    /// An outline in dashes: a place to add something, not something there.
    fn dashed(&self, frame: CGRect, radius: CGFloat, color: u32, dashes: bool) -> Retained<NSView> {
        let view = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
        view.setWantsLayer(true);
        let shape = CAShapeLayer::new();
        let path = CGMutablePath::new();
        let bounds = rect(0.5, 0.5, frame.size.width - 1.0, frame.size.height - 1.0);
        let radius = radius.min(bounds.size.height / 2.0);
        unsafe {
            CGMutablePath::add_rounded_rect(Some(&path), std::ptr::null(), bounds, radius, radius);
        }
        shape.setPath(Some(&path));
        shape.setFillColor(None);
        shape.setStrokeColor(Some(&rgb(color)));
        shape.setLineWidth(1.0);
        if dashes {
            let dash =
                NSArray::from_retained_slice(&[NSNumber::new_f64(3.0), NSNumber::new_f64(3.0)]);
            shape.setLineDashPattern(Some(&dash));
        }
        if let Some(layer) = view.layer() {
            layer.addSublayer(&shape);
        }
        view
    }

    /// A tab: a count beside its name, or a small meter while a track plays.
    /// A transparent button on top takes the click.
    fn tab(
        &self,
        title: &str,
        action: Sel,
        selected: bool,
        count: Option<usize>,
        meter: bool,
        at: CGPoint,
    ) -> Retained<NSView> {
        let p = self.palette;
        let font = self.font(12.5, Weight::Semibold);
        let text = text_width(title, &font);
        let count_text = count.map(|n| n.to_string());
        let count_font = self.font(11.0, Weight::Semibold);
        let count_width = count_text
            .as_deref()
            .map(|t| text_width(t, &count_font) + 2.0);
        let meter_width = 3.0 * 2.0 + 2.0 * 1.5;
        let mut width = 11.0 + text + 11.0;
        if let Some(w) = count_width {
            width += 5.0 + w;
        }
        if meter {
            width += 6.0 + meter_width;
        }
        let height = 28.0;
        let view = if selected {
            self.box_view(rect(at.x, at.y, width, height), p.raised, height / 2.0)
        } else {
            let view =
                NSView::initWithFrame(NSView::alloc(self.mtm), rect(at.x, at.y, width, height));
            view.setWantsLayer(true);
            view
        };
        let color = if selected { p.primary } else { p.secondary };
        // A label pads its text by a few points each side.
        view.addSubview(&self.label(
            title,
            12.5,
            Weight::Semibold,
            color,
            rect(8.0, (height - 16.0) / 2.0, text + 8.0, 16.0),
        ));
        let mut x = 11.0 + text + 5.0;
        if let (Some(label), Some(w)) = (count_text, count_width) {
            view.addSubview(&self.label(
                &label,
                11.0,
                Weight::Semibold,
                p.done,
                rect(x - 3.0, (height - 14.0) / 2.0, w + 6.0, 14.0),
            ));
            x += w + 6.0;
        }
        if meter && let Some(layer) = view.layer() {
            for (i, (scale, duration)) in [(0.45, 0.42), (1.0, 0.55), (0.7, 0.38)]
                .into_iter()
                .enumerate()
            {
                let bar = CALayer::new();
                bar.setAnchorPoint(CGPoint::new(0.5, 0.0));
                bar.setBounds(rect(0.0, 0.0, 2.0, 9.0));
                bar.setPosition(CGPoint::new(
                    x + i as CGFloat * 3.5 + 1.0,
                    (height - 9.0) / 2.0,
                ));
                bar.setCornerRadius(1.0);
                bar.setBackgroundColor(Some(&rgb(color)));
                bar.setTransform(CATransform3D::new_scale(1.0, scale, 1.0));
                if !reduce_motion() {
                    let pulse = CABasicAnimation::animationWithKeyPath(Some(ns_string!(
                        "transform.scale.y"
                    )));
                    unsafe {
                        pulse.setFromValue(Some(NSNumber::new_f64(0.35).as_ref()));
                        pulse.setToValue(Some(NSNumber::new_f64(1.0).as_ref()));
                    }
                    pulse.setDuration(duration);
                    pulse.setAutoreverses(true);
                    pulse.setRepeatCount(f32::INFINITY);
                    bar.addAnimation_forKey(&pulse, Some(ns_string!("pulse")));
                }
                layer.addSublayer(&bar);
            }
        }
        let button = self.new_button(title, action, rect(0.0, 0.0, width, height));
        button.setTransparent(true);
        button.setContentTintColor(Some(&ns_color(color)));
        rounded(&button, height / 2.0);
        view.addSubview(&button);
        view
    }

    /// The drawer's box under the tabs, `height` tall from `top`.
    fn drawer_box(
        &self,
        content: &NSView,
        left: CGFloat,
        width: CGFloat,
        top: CGFloat,
        height: CGFloat,
    ) -> Retained<NSView> {
        let drawer = self.card(rect(left, top - height, width, height));
        content.addSubview(&drawer);
        drawer
    }

    /// A choice in a drawer, filled like Allow while it's the one picked.
    /// `id` goes in its identifier. Returns its width.
    #[allow(clippy::too_many_arguments)]
    fn choice(
        &self,
        view: &NSView,
        title: &str,
        id: &str,
        on: bool,
        action: Sel,
        x: CGFloat,
        y: CGFloat,
        room: CGFloat,
    ) -> Option<(Retained<PealButton>, CGFloat)> {
        let p = self.palette;
        let font = self.font(12.0, Weight::Semibold);
        let natural = text_width(title, &font) + 20.0;
        // Cut short down to 60 pt; past that the line ends.
        if room < natural.min(60.0) {
            return None;
        }
        let width = natural.min(room);
        let button = self.pill_button(
            title,
            action,
            Some(if on { p.allow } else { p.chip.into() }),
            if on { p.allow_text } else { p.working_text },
            rect(x, y, width, 26.0),
        );
        round(&button);
        button.setFont(Some(&font));
        if let Some(cell) = button.cell() {
            cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        }
        mark(&button, id, None);
        view.addSubview(&button);
        Some((button, width))
    }

    /// All of keep awake: how long, until which session, more time while
    /// timed, the lid, and off.
    fn awake_drawer(
        &self,
        content: &NSView,
        left: CGFloat,
        width: CGFloat,
        top: CGFloat,
    ) -> CGFloat {
        const LINE: CGFloat = 26.0;
        const GAP: CGFloat = 10.0;
        let p = self.palette;
        let model = &self.panel_model;
        let current = model.awake.as_ref();
        let timed = matches!(current, Some(AwakeRow::Left { .. }));
        let busy: Vec<&SessionRow> = model
            .sessions
            .iter()
            .filter(|s| s.state != SessionState::Finished && !s.command)
            .collect();
        let height = 12.0
            + 18.0
            + GAP
            + LINE
            + if busy.is_empty() { 0.0 } else { GAP + LINE }
            + if timed { GAP + LINE } else { 0.0 }
            + 2.0 * GAP
            + 32.0
            + if current.is_some() { GAP + 28.0 } else { 0.0 }
            + 12.0;
        let drawer = self.drawer_box(content, left, width, top, height);
        let inner = width - 24.0;
        let mut y = height - 12.0 - 18.0;
        drawer.addSubview(
            &self.heading("Keep the Mac awake", rect(10.0, y + 2.0, inner / 2.0, 14.0)),
        );
        let status = self.label(
            &current.map_or("Off".to_string(), |awake| {
                panel_view::awake_status(awake, crate::usage::Clock::local())
            }),
            11.5,
            Weight::Regular,
            p.secondary,
            rect(12.0 + inner / 2.0, y + 1.0, inner / 2.0, 15.0),
        );
        status.setAlignment(NSTextAlignment::Right);
        drawer.addSubview(&status);

        // A line of choices, after a small heading when it has one.
        let line =
            |y: CGFloat, heading: Option<&str>, choices: Vec<(String, String, bool, &str)>| {
                let mut x = 12.0;
                if let Some(heading) = heading {
                    let w = self.heading_width(heading);
                    drawer.addSubview(&self.heading(heading, rect(x - 2.0, y + 6.0, w, 14.0)));
                    x += w + 6.0;
                }
                for (title, id, on, hint) in choices {
                    let Some((button, w)) = self.choice(
                        &drawer,
                        &title,
                        &id,
                        on,
                        sel!(keepAwake:),
                        x,
                        y,
                        12.0 + inner - x,
                    ) else {
                        break;
                    };
                    if !hint.is_empty() {
                        self.hint(&button, hint);
                    }
                    x += w + 6.0;
                }
            };
        y -= GAP + LINE;
        let mut times = Vec::new();
        for (title, secs) in [
            ("15 min", 900),
            ("30 min", 1800),
            ("1 h", 3600),
            ("2 h", 7200),
            ("4 h", 14400),
            ("8 h", 28800),
        ] {
            // Lit while the time running is the one picked; added time
            // makes it a length of its own.
            let on = matches!(current, Some(AwakeRow::Left { of, .. }) if of.as_secs() == secs);
            times.push((title.to_string(), format!("for:{secs}"), on, ""));
        }
        times.push((
            "Indefinitely".into(),
            "always".into(),
            matches!(current, Some(AwakeRow::Always)),
            "Until you turn it off here.",
        ));
        line(y, None, times);
        if !busy.is_empty() {
            y -= GAP + LINE;
            let mut sessions: Vec<(String, String, bool, &str)> = Vec::new();
            if busy.len() > 1 {
                sessions.push((
                    "Every session is done".into(),
                    "all".into(),
                    matches!(current, Some(AwakeRow::Sessions)),
                    "Until no session is working or waiting.",
                ));
            }
            for s in &busy {
                let on = matches!(current, Some(AwakeRow::Session(id, _)) if *id == s.id);
                // The project says which, unless two share it.
                let project = crate::store::project_name(&s.folder);
                let shared = busy
                    .iter()
                    .filter(|other| crate::store::project_name(&other.folder) == project)
                    .count()
                    > 1;
                let name = if shared {
                    crate::store::session_name(&s.folder, s.title.as_deref(), &s.id)
                } else {
                    project
                };
                sessions.push((
                    format!("{name} is done"),
                    format!("session:{}", s.id),
                    on,
                    "Until this session finishes.",
                ));
            }
            line(y, Some("Until"), sessions);
        }
        if timed {
            y -= GAP + LINE;
            line(
                y,
                Some("Add"),
                [("+15 min", 900), ("+1 h", 3600), ("+4 h", 14400)]
                    .into_iter()
                    .map(|(title, secs)| (title.to_string(), format!("add:{secs}"), false, ""))
                    .collect(),
            );
        }

        y -= 2.0 * GAP + 32.0;
        drawer.addSubview(&self.box_view(rect(12.0, y + 32.0 + GAP, inner, 1.0), p.border, 0.0));
        let power = model.power;
        let lid_note = if !model.lid_ready {
            "Asks for your password once".to_string()
        } else if model.lid == Lid::Off {
            "The Mac sleeps when you close it".to_string()
        } else if model.lid == Lid::Charger && power.on_battery {
            "Paused on battery".to_string()
        } else {
            power
                .percent
                .filter(|_| power.on_battery)
                .map_or("Stays awake, screen off".to_string(), |percent| {
                    format!("On battery · {percent}%")
                })
        };
        drawer.addSubview(&self.label(
            "With the lid closed",
            12.5,
            Weight::Semibold,
            p.primary,
            rect(10.0, y + 16.0, inner / 2.0, 16.0),
        ));
        drawer.addSubview(&self.label(
            &lid_note,
            11.5,
            Weight::Regular,
            p.secondary,
            rect(10.0, y, inner / 2.0, 15.0),
        ));
        let lids = [
            (
                "Off",
                "lid:off",
                Lid::Off,
                "Closing the lid puts the Mac to sleep, as usual.",
            ),
            (
                "On charger",
                "lid:charger",
                Lid::Charger,
                "Stays awake with the lid closed while it's plugged in.",
            ),
            (
                "On battery too",
                "lid:battery",
                Lid::Battery,
                "Stays awake with the lid closed on battery too, down to 5%.",
            ),
        ];
        let font = self.font(12.0, Weight::Semibold);
        let widths: Vec<CGFloat> = lids
            .iter()
            .map(|(title, ..)| text_width(title, &font) + 20.0)
            .collect();
        let seg_w = widths.iter().sum::<CGFloat>() + 4.0;
        let seg_x = 12.0 + inner - seg_w;
        drawer.addSubview(&self.box_view(
            rect(seg_x, y + 1.0, seg_w, 30.0),
            p.chip,
            8.0_f64.min(p.row_radius),
        ));
        let mut x = seg_x + 2.0;
        for ((title, id, lid, hint), w) in lids.into_iter().zip(widths) {
            let on = model.lid == lid;
            let segment = self.pill_button(
                title,
                sel!(keepAwake:),
                on.then_some(p.allow),
                if on { p.allow_text } else { p.secondary },
                rect(x, y + 3.0, w, 26.0),
            );
            segment.setFont(Some(&font));
            if let Some(layer) = segment.layer() {
                layer.setCornerRadius(6.0_f64.min(p.row_radius));
            }
            mark(&segment, id, None);
            self.hint(&segment, hint);
            drawer.addSubview(&segment);
            x += w;
        }
        if current.is_some() {
            y -= GAP + 28.0;
            let off = self.pill_button(
                "Turn off",
                sel!(keepAwake:),
                Some(p.raised.into()),
                p.primary,
                rect(12.0 + inner - 84.0, y, 84.0, 28.0),
            );
            off.setFont(Some(&font));
            mark(&off, "off", None);
            drawer.addSubview(&off);
        }
        top - height - 8.0
    }

    /// Wake me is on: whose news comes through, how many arrivals have
    /// waited, and Stop. Or ⌃⌥W found several working: which one?
    fn wake_drawer(
        &self,
        content: &NSView,
        view: &PanelView,
        left: CGFloat,
        width: CGFloat,
        top: CGFloat,
    ) -> CGFloat {
        const HEIGHT: CGFloat = 52.0;
        let p = self.palette;
        let (title, note, button, action) = match &view.wake {
            Some((name, held)) => (
                format!("Waking you when {name} is done"),
                match held {
                    0 => "Everything else waits, unless it needs Touch ID".to_string(),
                    1 => "1 arrival has waited · Touch ID still comes through".to_string(),
                    n => format!("{n} arrivals have waited · Touch ID still comes through"),
                },
                "Stop",
                sel!(stopWake:),
            ),
            None if self.picking_wake() => {
                let picks = view.rows.iter().filter(|row| row.pick.is_some()).count();
                let shortcut = crate::hotkey::display(&self.config.shortcuts.wake);
                (
                    "Wake you when which one is done?".to_string(),
                    format!(
                        "{shortcut} with {picks} working: click a moon, or press 1–{}",
                        picks.clamp(1, 4)
                    )
                    .trim_start()
                    .to_string(),
                    "Cancel",
                    sel!(wakeDrawer:),
                )
            }
            None => return top,
        };
        let drawer = self.drawer_box(content, left, width, top, HEIGHT);
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("moon.fill"),
            None,
        );
        let moon = NSImageView::initWithFrame(
            NSImageView::alloc(self.mtm),
            rect(12.0, (HEIGHT - 18.0) / 2.0, 18.0, 18.0),
        );
        moon.setImage(image.as_deref());
        moon.setContentTintColor(Some(&ns_color(p.primary)));
        drawer.addSubview(&moon);
        let button_w = text_width(button, &self.font(12.5, Weight::Semibold)) + 24.0;
        let text_w = width - 40.0 - button_w - 22.0;
        drawer.addSubview(&self.label(
            &title,
            13.0,
            Weight::Semibold,
            p.primary,
            rect(38.0, 27.0, text_w, 17.0),
        ));
        drawer.addSubview(&self.label(
            &note,
            11.5,
            Weight::Regular,
            p.secondary,
            rect(38.0, 10.0, text_w, 15.0),
        ));
        let stop = self.pill_button(
            button,
            action,
            (button == "Stop").then_some(p.raised.into()),
            if button == "Stop" {
                p.primary
            } else {
                p.secondary
            },
            rect(
                width - 12.0 - button_w,
                (HEIGHT - 28.0) / 2.0,
                button_w,
                28.0,
            ),
        );
        stop.setFont(Some(&self.font(12.5, Weight::Semibold)));
        if button == "Stop" {
            self.hint(
                &stop,
                "Everything arrives again, starting with what waited.",
            );
        }
        drawer.addSubview(&stop);
        top - HEIGHT - 8.0
    }

    /// The New session form, in the drawer: which project, what to do, how
    /// much it may do without asking. Return in the field starts it.
    fn new_form(
        &mut self,
        content: &NSView,
        left: CGFloat,
        width: CGFloat,
        top: CGFloat,
    ) -> CGFloat {
        let p = self.palette;
        let typed = self
            .compose
            .prompt
            .as_ref()
            .map(|field| field.stringValue().to_string())
            .unwrap_or_default();
        let note = match (
            &self.compose.error,
            self.compose.projects.get(self.compose.project),
        ) {
            (Some(error), _) => Some((error.clone(), p.waiting_text)),
            (None, Some(folder)) => Some((
                format!(
                    "Runs headless in {} and shows up below as a row of its own",
                    home_relative(folder)
                ),
                p.done,
            )),
            (None, None) => None,
        };
        let note_h = if note.is_some() { 8.0 + 15.0 } else { 0.0 };
        let height = 12.0 + 26.0 + 10.0 + 14.0 + 4.0 + 30.0 + 10.0 + 26.0 + note_h + 12.0;
        let drawer = self.drawer_box(content, left, width, top, height);
        let inner = width - 24.0;
        let mut y = height - 12.0 - 26.0;

        let start_w = self.heading_width("Start in");
        drawer.addSubview(&self.heading("Start in", rect(10.0, y + 6.0, start_w, 14.0)));
        if self.compose.projects.is_empty() {
            drawer.addSubview(&self.label(
                "No recent projects. Run Claude Code in one first.",
                12.0,
                Weight::Regular,
                p.secondary,
                rect(18.0 + start_w, y + 5.0, inner - start_w - 6.0, 16.0),
            ));
        }
        let mut x = 18.0 + start_w;
        for (index, folder) in self.compose.projects.iter().enumerate() {
            let name = crate::store::project_name(folder);
            let picked = index == self.compose.project;
            let Some((chip, w)) = self.choice(
                &drawer,
                &name,
                &index.to_string(),
                picked,
                sel!(dispatchProject:),
                x,
                y,
                12.0 + inner - x,
            ) else {
                break;
            };
            self.hint(&chip, &home_relative(folder));
            x += w + 6.0;
        }

        y -= 10.0 + 14.0;
        drawer.addSubview(&self.heading("What should it do?", rect(10.0, y, inner, 14.0)));
        y -= 4.0 + 30.0;
        let well = self.box_view(
            rect(12.0, y, inner, 30.0),
            p.inset,
            8.0_f64.min(p.row_radius),
        );
        if let Some(layer) = well.layer() {
            layer.setBorderWidth(1.0);
            layer.setBorderColor(Some(&cg(p.border)));
        }
        drawer.addSubview(&well);
        let field = NSTextField::initWithFrame(
            NSTextField::alloc(self.mtm),
            rect(22.0, y + 6.0, inner - 20.0, 18.0),
        );
        field.setEditable(true);
        field.setSelectable(true);
        field.setBezeled(false);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&self.font(13.0, Weight::Regular)));
        field.setTextColor(Some(&ns_color(p.primary)));
        field.setPlaceholderString(Some(ns_string!("Fix the failing checkout tests")));
        if let Some(cell) = field.cell() {
            cell.setScrollable(true);
        }
        field.setStringValue(&NSString::from_str(&typed));
        field.setEditable(!self.compose.starting);
        let target: &AnyObject = &self.actions;
        unsafe { field.setTarget(Some(target)) };
        unsafe { field.setAction(Some(sel!(dispatchStart:))) };
        drawer.addSubview(&field);

        y -= 10.0 + 26.0;
        let mut x = 12.0;
        for (index, (label, _, hint)) in crate::dispatch::MODES.iter().enumerate() {
            let Some((chip, w)) = self.choice(
                &drawer,
                label,
                &index.to_string(),
                index == self.compose.mode,
                sel!(dispatchMode:),
                x,
                y,
                200.0,
            ) else {
                break;
            };
            self.hint(&chip, hint);
            x += w + 6.0;
        }
        let start_w = 74.0;
        let start = self.pill_button(
            if self.compose.starting {
                "Starting…"
            } else {
                "Start  ↩"
            },
            sel!(dispatchStart:),
            Some(p.allow),
            p.allow_text,
            rect(12.0 + inner - start_w, y - 1.0, start_w, 28.0),
        );
        start.setFont(Some(&self.font(12.5, Weight::Semibold)));
        start.setEnabled(!self.compose.starting);
        drawer.addSubview(&start);
        let worktree = "In a worktree";
        let worktree_w = text_width(worktree, &self.font(12.0, Weight::Regular)) + 6.0;
        let separate = NSSwitch::initWithFrame(NSSwitch::alloc(self.mtm), CGRect::ZERO);
        separate.setControlSize(NSControlSize::Small);
        let switch: CGSize = unsafe { msg_send![&*separate, fittingSize] };
        let switch_x = 12.0 + inner - start_w - 12.0 - worktree_w - 6.0 - switch.width;
        separate.setFrame(rect(
            switch_x,
            y + (26.0 - switch.height) / 2.0,
            switch.width,
            switch.height,
        ));
        separate.setState(if self.compose.separate {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        self.target(&separate, sel!(dispatchWorktree:));
        let worktree_hint = "A branch of its own in a worktree, so it can't edit under your editor. Off, it edits your checkout.";
        self.name(&separate, worktree);
        self.hint(&separate, worktree_hint);
        drawer.addSubview(&separate);
        let label = self.label(
            worktree,
            12.0,
            Weight::Regular,
            p.secondary,
            rect(switch_x + switch.width + 6.0, y + 5.0, worktree_w, 16.0),
        );
        self.hint(&label, worktree_hint);
        drawer.addSubview(&label);

        y -= 8.0 + 15.0;
        if let Some((note, color)) = note {
            drawer.addSubview(&self.label(
                &note,
                11.5,
                Weight::Regular,
                color,
                rect(10.0, y, inner, 15.0),
            ));
        }
        self.compose.prompt = Some(field);
        top - height - 8.0
    }

    /// Sessions grouped by what they need from you: Needs you whole, then
    /// Working and Finished up to a screenful, each with "+N more".
    #[allow(clippy::too_many_arguments)]
    fn sessions_tab(
        &self,
        content: &NSView,
        view: &PanelView,
        arrived: &[&str],
        opening: bool,
        left: CGFloat,
        width: CGFloat,
        mut y: CGFloat,
        read: &[(String, CGFloat)],
    ) -> (CGFloat, Vec<String>, Scrolled, Drawn) {
        let mut too_long = Vec::new();
        let mut scrolled = Vec::new();
        let mut drawn = Vec::new();
        if view.rows.is_empty() {
            return (
                self.no_sessions(content, left, width, y),
                too_long,
                scrolled,
                drawn,
            );
        }
        // Every row at one line of detail, then whatever the canvas has left
        // shared among the rows with a detail.
        let groups = {
            let mut groups: Vec<Group> = view.rows.iter().map(|row| row.group).collect();
            groups.dedup();
            groups
        };
        let one_line: CGFloat = view
            .rows
            .iter()
            .map(|row| {
                let detail = if self.detail_of(row).is_some() {
                    17.0
                } else {
                    0.0
                };
                self.row_height(row, detail, self.inline_answer(row).is_some()) + row_gap(row)
            })
            .sum::<CGFloat>()
            + groups.len() as CGFloat * GROUP_HEAD
            + groups.len() as CGFloat * MORE_ROW
            + KEYS_ROW;
        let with_detail = view
            .rows
            .iter()
            .filter(|row| self.detail_of(row).is_some())
            .count()
            .max(1);
        let spare = (y - 24.0 - one_line).max(0.0);
        let lines = (1 + (spare / DETAIL_LINE / with_detail as CGFloat) as isize).min(DETAIL_LINES);
        let mut group = None;
        let mut cut = 0;
        for (index, row) in view.rows.iter().enumerate() {
            if group != Some(row.group) {
                if let Some(done) = group {
                    y = self.more_button(content, view, done, left, width, y);
                }
                group = Some(row.group);
                y = self.group_heading(content, view, row.group, left, width, y);
            }
            let key = request_key(&row.id, row.request);
            let place = read
                .iter()
                .find(|(read, _)| *read == key)
                .map_or(0.0, |(_, place)| *place);
            let detail = self.row_detail(row, width, lines, place);
            let height = self.row_height(
                row,
                detail.as_ref().map_or(0.0, |d| d.height),
                detail.as_ref().is_some_and(|d| d.inline),
            );
            // Past the canvas, the rest are counted.
            if y - height < 40.0 {
                cut = view.rows.len() - index;
                break;
            }
            if let Some(detail) = &detail {
                if detail.too_long && row.approval.is_some() {
                    too_long.push(row.id.clone());
                }
                if let Some(scroll) = &detail.scroll {
                    scrolled.push((key, scroll.clone()));
                }
            }
            y -= height;
            let selected = view.selected == Some(index);
            let frame = rect(left, y, width, height);
            let row_view = self.session_row(row, detail, selected, frame);
            if opening {
                rise(&row_view, CONTENT_DELAY + ROW_STAGGER * (index + 1) as f64);
            } else if arrived.contains(&row.id.as_str()) {
                slide_in(&row_view);
            }
            content.addSubview(&row_view);
            drawn.push((row_view, frame));
            y -= row_gap(row);
        }
        if cut > 0 {
            y -= 16.0;
            content.addSubview(&self.label(
                &format!("+{cut} more"),
                12.0,
                Weight::Regular,
                self.palette.secondary,
                rect(left + 4.0, y, width, 16.0),
            ));
        } else if let Some(done) = group {
            y = self.more_button(content, view, done, left, width, y);
        }
        if group != Some(Group::NeedsYou) {
            y -= CARD_GAP - FLAT_GAP;
        }
        if self.keyboard && !self.composing() {
            y = self.key_hints(content, view, left, width, y);
        }
        (y, too_long, scrolled, drawn)
    }

    /// A group's heading: what its sessions need, and how many. Needs you
    /// carries Allow all when several ask for the same call.
    fn group_heading(
        &self,
        content: &NSView,
        view: &PanelView,
        group: Group,
        left: CGFloat,
        width: CGFloat,
        top: CGFloat,
    ) -> CGFloat {
        let p = self.palette;
        let count = |state| {
            self.panel_model
                .sessions
                .iter()
                .filter(|s| s.state == state)
                .count()
        };
        let (title, hint) = match group {
            Group::NeedsYou => (
                format!("Needs you · {}", count(SessionState::Waiting)),
                "Waiting on you: a request to allow, a question or a plan. Always shown in full.",
            ),
            Group::Working => (
                format!("Working · {}", count(SessionState::Working)),
                "In a turn right now, or a command under peal run. The moon wakes you when a session is done.",
            ),
            Group::Finished => (
                "Finished".to_string(),
                "Done with their turn. A click opens the session where it runs.",
            ),
        };
        let y = top - GROUP_HEAD;
        let title_w = self.heading_width(&title);
        let label = self.heading(&title, rect(left + 4.0, y + 4.0, title_w, 14.0));
        self.hint(&label, hint);
        content.addSubview(&label);
        if group == Group::NeedsYou
            && let Some(alike) = view
                .alike
                .as_ref()
                .filter(|alike| alike.detail.chars().count() <= DETAIL_CHARS)
        {
            let button_font = self.font(12.0, Weight::Semibold);
            let button_w = text_width(&alike.button, &button_font) + 22.0;
            let button = self.pill_button(
                &alike.button,
                sel!(allowAll:),
                Some(p.allow),
                p.allow_text,
                rect(left + width - button_w, y, button_w, 22.0),
            );
            button.setFont(Some(&button_font));
            self.hint(
                &button,
                &format!(
                    "{}: allow each once. No rule is saved, and nothing else is let through. {}.",
                    alike.heading, alike.whose
                ),
            );
            let members: Vec<String> = alike
                .members
                .iter()
                .map(|(session, request)| format!("{session}\u{1f}{request}"))
                .collect();
            let _: () = unsafe {
                msg_send![&*button, setIdentifier: &*NSString::from_str(&members.join("\u{1e}"))]
            };
            content.addSubview(&button);
            let first = alike.detail.lines().next().unwrap_or_default();
            let want = format!("{} want {first}", alike.members.len());
            let want_x = left + 4.0 + title_w + 12.0;
            let want_w = (left + width - button_w - 8.0 - want_x).max(0.0);
            let label = self.label(
                &want,
                11.5,
                Weight::Regular,
                p.secondary,
                rect(want_x, y + 3.0, want_w, 15.0),
            );
            // The command in the code face, as it reads in the rows.
            let lead = format!("{} want ", alike.members.len());
            let string = NSMutableAttributedString::initWithString(
                NSMutableAttributedString::alloc(),
                &NSString::from_str(&want),
            );
            let lead_len = lead.encode_utf16().count();
            let code = NSRange::new(lead_len, want.encode_utf16().count() - lead_len);
            unsafe {
                string.addAttribute_value_range(
                    NSFontAttributeName,
                    &self.font(11.5, Weight::Regular),
                    NSRange::new(0, lead_len),
                );
                string.addAttribute_value_range(
                    NSForegroundColorAttributeName,
                    &ns_color(p.secondary),
                    NSRange::new(0, want.encode_utf16().count()),
                );
                string.addAttribute_value_range(
                    NSFontAttributeName,
                    &NSFont::monospacedSystemFontOfSize_weight(11.0, NSFontWeightRegular),
                    code,
                );
                string.addAttribute_value_range(
                    NSForegroundColorAttributeName,
                    &ns_color(p.code),
                    code,
                );
            }
            label.setAttributedStringValue(&string);
            label.setAlignment(NSTextAlignment::Right);
            label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            content.addSubview(&label);
        }
        y - 4.0
    }

    /// "+N more working" under a group cut at a screenful, or "Show fewer"
    /// once opened.
    fn more_button(
        &self,
        content: &NSView,
        view: &PanelView,
        group: Group,
        left: CGFloat,
        width: CGFloat,
        y: CGFloat,
    ) -> CGFloat {
        let p = self.palette;
        let (more, state, cap, word) = match group {
            Group::NeedsYou => return y,
            Group::Working => (
                view.more_working,
                SessionState::Working,
                self.config.panel.rows,
                "working",
            ),
            Group::Finished => (
                view.more_finished,
                SessionState::Finished,
                self.config.panel.finished_rows,
                "finished",
            ),
        };
        let total = self
            .panel_model
            .sessions
            .iter()
            .filter(|s| s.state == state)
            .count();
        let title = if more > 0 {
            format!("+{more} more {word}")
        } else if self.all && total > cap {
            "Show fewer".to_string()
        } else {
            return y;
        };
        let font = self.font(12.0, Weight::Semibold);
        let w = text_width(&title, &font) + 24.0;
        let button = self.pill_button(
            &title,
            sel!(showAll:),
            None,
            p.secondary,
            rect(
                left + (width - w) / 2.0,
                y - MORE_ROW + 4.0,
                w,
                MORE_ROW - 4.0,
            ),
        );
        button.setFont(Some(&font));
        content.addSubview(&button);
        y - MORE_ROW
    }

    /// While the keyboard has the panel: what its keys do.
    fn key_hints(
        &self,
        content: &NSView,
        view: &PanelView,
        left: CGFloat,
        width: CGFloat,
        y: CGFloat,
    ) -> CGFloat {
        let p = self.palette;
        let selected = view.selected.and_then(|at| view.rows.get(at));
        let ret = match selected.map(|row| (&row.ask, row.request.is_some())) {
            Some((Some(Ask::Questions(_)), true)) => Some("picks, then sends"),
            Some((_, true)) => Some("allows"),
            _ => None,
        };
        let mut hints: Vec<(Vec<&str>, &str)> = vec![(vec!["↑", "↓"], "move")];
        if self.picking_wake() {
            hints.push((vec!["1–4"], "wakes you for that one"));
        } else if let Some(ret) = ret {
            hints.push((vec!["Return"], ret));
        }
        hints.push((vec!["Esc"], "closes, nothing denied"));
        let key_font = self.font(10.5, Weight::Semibold);
        let text_font = self.font(11.0, Weight::Regular);
        let widths: Vec<CGFloat> = hints
            .iter()
            .map(|(keys, text)| {
                keys.iter()
                    .map(|key| text_width(key, &key_font) + 14.0 + 3.0)
                    .sum::<CGFloat>()
                    + 2.0
                    + text_width(text, &text_font)
            })
            .collect();
        let total = widths.iter().sum::<CGFloat>() + 14.0 * (hints.len() - 1) as CGFloat;
        let mut x = left + (width - total) / 2.0;
        let line_y = y - KEYS_ROW + 4.0;
        for ((keys, text), w) in hints.iter().zip(widths) {
            let mut kx = x;
            for key in keys {
                let key_w = text_width(key, &key_font) + 14.0;
                let cap = self.box_view(rect(kx, line_y, key_w, 16.0), p.raised, 4.0);
                cap.addSubview(&self.label(
                    key,
                    10.5,
                    Weight::Semibold,
                    p.primary,
                    rect(0.0, 1.0, key_w, 14.0),
                ));
                if let Some(label) = cap.subviews().firstObject()
                    && let Ok(label) = label.downcast::<NSTextField>()
                {
                    label.setAlignment(NSTextAlignment::Center);
                }
                content.addSubview(&cap);
                kx += key_w + 3.0;
            }
            content.addSubview(&self.label(
                text,
                11.0,
                Weight::Regular,
                p.done,
                rect(kx, line_y + 1.0, w - (kx - x) + 6.0, 15.0),
            ));
            x += w + 14.0;
        }
        y - KEYS_ROW
    }

    /// No sessions: what the tab is for, and the way to start one here.
    fn no_sessions(&self, content: &NSView, left: CGFloat, width: CGFloat, y: CGFloat) -> CGFloat {
        let p = self.palette;
        let shortcut = crate::hotkey::display(&self.config.shortcuts.new_session);
        let foot = if shortcut.is_empty() { 0.0 } else { 8.0 + 15.0 };
        let height = 22.0 + 18.0 + 8.0 + 30.0 + 8.0 + 28.0 + foot + 22.0;
        let card = self.card(rect(left, y - height, width, height));
        let centered = |label: Retained<NSTextField>| {
            label.setAlignment(NSTextAlignment::Center);
            card.addSubview(&label);
        };
        let mut top = height - 22.0 - 18.0;
        centered(self.label(
            "No sessions right now",
            13.5,
            Weight::Semibold,
            p.primary,
            rect(0.0, top, width, 18.0),
        ));
        for line in [
            "Start Claude Code in a terminal, VS Code or the Claude app and it appears here.",
            "Or start one from here.",
        ] {
            top -= if line.starts_with("Or") {
                15.0
            } else {
                8.0 + 15.0
            };
            centered(self.label(
                line,
                11.5,
                Weight::Regular,
                p.secondary,
                rect(0.0, top, width, 15.0),
            ));
        }
        top -= 8.0 + 28.0;
        let title = "+ New session";
        let w = text_width(title, &self.font(12.5, Weight::Semibold)) + 24.0;
        let button = self.pill_button(
            title,
            sel!(showNew:),
            Some(p.allow),
            p.allow_text,
            rect((width - w) / 2.0, top, w, 28.0),
        );
        button.setFont(Some(&self.font(12.5, Weight::Semibold)));
        card.addSubview(&button);
        if !shortcut.is_empty() {
            top -= 8.0 + 15.0;
            centered(self.label(
                &format!("{shortcut} from anywhere"),
                11.5,
                Weight::Regular,
                p.done,
                rect(0.0, top, width, 15.0),
            ));
        }
        content.addSubview(&card);
        y - height - 8.0
    }

    /// Every tool call changes a working row's status line, and rebuilding
    /// the whole panel for it costs milliseconds of main thread. When only
    /// rows' heads changed, those rows are drawn again in their frames.
    /// Rows with a detail, a request or a run bar are left to the full
    /// build: those carry scroll positions and countdowns.
    fn redraw_rows(&mut self, view: &PanelView) -> bool {
        let Some(shown) = &self.shown else {
            return false;
        };
        let rest = |v: &PanelView| PanelView {
            rows: Vec::new(),
            ..structure(v)
        };
        if shown.tab != Tab::Sessions
            || shown.rows.len() != view.rows.len()
            || rest(shown) != rest(view)
        {
            return false;
        }
        let mut changed = Vec::new();
        for (index, (old, new)) in shown.rows.iter().zip(&view.rows).enumerate() {
            if old == new {
                continue;
            }
            let plain =
                |row: &RowView| row.detail.is_none() && row.approval.is_none() && row.run.is_none();
            if !plain(old) || !plain(new) || !same_shape(old, new) {
                return false;
            }
            let Some((drawn, frame)) = self.drawn_rows.get(index) else {
                return false;
            };
            changed.push((index, drawn.clone(), *frame));
        }
        for (index, old, frame) in changed {
            let selected = view.selected == Some(index);
            let row = self.session_row(&view.rows[index], None, selected, frame);
            if let Some(parent) = unsafe { old.superview() } {
                parent.replaceSubview_with(&old, &row);
            }
            self.drawn_rows[index] = (row, frame);
        }
        true
    }

    /// What a row waits on, in words. The lane says what kind of call it is;
    /// a command reads as itself.
    fn detail_of(&self, row: &RowView) -> Option<String> {
        self.question_text(row).or_else(|| {
            let detail = row.detail.as_deref()?;
            Some(match detail.strip_prefix("Bash: ") {
                Some(command) => format!("{PROMPT}{command}"),
                None => detail.to_string(),
            })
        })
    }

    /// `detail_of` laid out in a row of `width`: beside its answers when it
    /// fits on their line.
    fn row_detail(
        &self,
        row: &RowView,
        width: CGFloat,
        lines: isize,
        place: CGFloat,
    ) -> Option<Detail> {
        let detail = self.detail_of(row)?;
        let prose = row.ask.is_some();
        let full = self.detail_width(row, width);
        if let Some(answer) = self.inline_answer(row) {
            let narrow = self.detail_text(&detail, full - answer, 1, place, prose);
            if narrow.height <= 17.0 && !narrow.too_long && narrow.scroll.is_none() {
                return Some(Detail {
                    inline: true,
                    ..narrow
                });
            }
        }
        Some(self.detail_text(&detail, full, lines, place, prose))
    }

    /// The command or question a row waits on, wrapped rather than cut to
    /// one line: Allow approves all of it, so all of it should show. Past
    /// `lines` it scrolls, starting `place` points from its top. Only text
    /// past `DETAIL_CHARS` is cut, and is `too_long` to allow. A shell
    /// command's program is bold, so the eye lands on what will run.
    fn detail_text(
        &self,
        detail: &str,
        width: CGFloat,
        lines: isize,
        place: CGFloat,
        prose: bool,
    ) -> Detail {
        // Laying out megabytes on the main thread would stall the notch.
        let shown: String = detail.chars().take(DETAIL_CHARS).collect();
        let too_long = shown.len() < detail.len();
        let text = NSTextField::wrappingLabelWithString(&NSString::from_str(&shown), self.mtm);
        // A question or a plan is prose; only a command is code.
        if prose {
            text.setFont(Some(&self.font(13.0, Weight::Regular)));
            text.setTextColor(Some(&ns_color(self.palette.primary)));
        } else {
            text.setAttributedStringValue(&self.command(&shown));
        }
        text.setLineBreakMode(NSLineBreakMode::ByCharWrapping);
        let fit = |width: CGFloat| -> CGFloat {
            text.setPreferredMaxLayoutWidth(width);
            let size: CGSize =
                unsafe { msg_send![&*text, sizeThatFits: CGSize::new(width, 1_000_000.0)] };
            size.height.ceil().max(17.0)
        };
        let most = 17.0 + (lines - 1) as CGFloat * DETAIL_LINE;
        let whole = fit(width);
        if whole <= most + 1.0 {
            text.setFrame(rect(8.0, 4.0, width, whole));
            return Detail {
                view: Retained::into_super(Retained::into_super(text)),
                height: whole,
                inline: false,
                too_long,
                scroll: None,
            };
        }
        let whole = fit(width - SCROLLER);
        text.setFrame(rect(0.0, 0.0, width - SCROLLER, whole));
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            rect(8.0, 4.0, width + 8.0, most),
        );
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        // An overlay scroller hides until you scroll, and nothing else
        // would say there is more to read before Allow.
        scroll.setScrollerStyle(NSScrollerStyle::Legacy);
        if let Some(scroller) = scroll.verticalScroller() {
            scroller.setControlSize(NSControlSize::Small);
        }
        scroll.setDocumentView(Some(&text));
        let clip = scroll.contentView();
        let end = (whole - most).max(0.0);
        let y = if text.isFlipped() { place } else { end - place };
        clip.scrollToPoint(CGPoint::new(0.0, y.clamp(0.0, end)));
        scroll.reflectScrolledClipView(&clip);
        Detail {
            view: Retained::into_super(scroll.clone()),
            height: most,
            inline: false,
            too_long,
            scroll: Some(scroll),
        }
    }

    fn command(&self, detail: &str) -> Retained<NSAttributedString> {
        let p = self.palette;
        let regular =
            NSFont::monospacedSystemFontOfSize_weight(12.0, unsafe { NSFontWeightRegular });
        let bold = NSFont::monospacedSystemFontOfSize_weight(12.0, unsafe { NSFontWeightBold });
        let string = NSMutableAttributedString::initWithString(
            NSMutableAttributedString::alloc(),
            &NSString::from_str(detail),
        );
        let all = NSRange::new(0, detail.encode_utf16().count());
        let program = program(detail);
        unsafe {
            string.addAttribute_value_range(NSFontAttributeName, &regular, all);
            string.addAttribute_value_range(NSForegroundColorAttributeName, &ns_color(p.code), all);
            if let Some(program) = program {
                string.addAttribute_value_range(NSFontAttributeName, &bold, program);
                string.addAttribute_value_range(
                    NSForegroundColorAttributeName,
                    &ns_color(p.primary),
                    program,
                );
            }
        }
        Retained::into_super(string)
    }

    /// A session in three lines at most: name and model; title and status;
    /// a quiet line for helpers, background work and Guard. The moon and
    /// the arrow are its only buttons. Under them, what it asks, its run's
    /// buttons, and opened, Now, Tasks, Helpers and Guard in one grid.
    fn session_row(
        &self,
        row: &RowView,
        detail: Option<Detail>,
        selected: bool,
        frame: CGRect,
    ) -> Retained<NSView> {
        let p = self.palette;
        let clickable = row.open_label.is_some() || row.expandable();
        let card = is_card(row);
        let (fills, radius) = if card {
            (RowFills::still(p.row), p.row_radius)
        } else {
            let rest = if row.expanded || selected {
                p.hover
            } else {
                Fill {
                    alpha: 0.0,
                    ..p.hover
                }
            };
            let hover = p.hover;
            (RowFills { rest, hover }, FLAT_RADIUS.min(p.row_radius))
        };
        let view = self.row_box(frame, clickable.then_some(row.id.as_str()), fills, radius);
        self.name(&view, &row.spoken());
        if let Some(layer) = view.layer() {
            if selected {
                layer.setBorderWidth(1.5);
                layer.setBorderColor(Some(&rgb(p.secondary)));
            } else if card {
                layer.setBorderWidth(1.0);
                layer.setBorderColor(Some(&cg(p.border)));
            }
        }
        let (w, h) = (frame.size.width, frame.size.height);
        if row.dimmed {
            view.setAlphaValue(0.55);
        }
        if row.compact {
            self.compact_row(&view, row, w, h);
            return view;
        }
        let head = head_height(row);
        let pad = row_pad(row);
        let mid = h - head / 2.0;
        let name_y = h - pad - 17.0;
        view.addSubview(&self.mark_view(row.tone, rect(12.0, name_y + 5.0, DOT, DOT)));

        let mut right = w - 10.0;
        if let Some(open) = row.open_label {
            right -= ACT;
            let arrow = self.act_button(
                "arrow.up.forward",
                open,
                sel!(openSession:),
                false,
                rect(right, mid - ACT / 2.0, ACT, ACT),
            );
            self.hint(&arrow, &format!("{open}: back to where it runs."));
            mark(&arrow, &row.id, None);
            view.addSubview(&arrow);
            right -= 6.0;
        }
        if let Some(woken) = row.wake {
            right -= ACT;
            let moon = self.act_button(
                "moon.fill",
                if woken {
                    "Stop waiting"
                } else {
                    "Wake me when done"
                },
                sel!(wakeMe:),
                woken,
                rect(right, mid - ACT / 2.0, ACT, ACT),
            );
            let wake = crate::hotkey::display(&self.config.shortcuts.wake);
            self.hint(
                &moon,
                &if woken {
                    "Waking you when this one is done. Click to stop: everything arrives again."
                        .to_string()
                } else if wake.is_empty() {
                    "Wake me when done: everything else waits until this finishes or needs you."
                        .to_string()
                } else {
                    format!(
                        "Wake me when done: everything else waits until this finishes or needs you. {wake} does it from anywhere."
                    )
                },
            );
            mark(&moon, &row.id, None);
            view.addSubview(&moon);
            if let Some(pick) = row.pick {
                let badge = self.box_view(rect(right - 4.0, mid + 6.0, 14.0, 14.0), p.primary, 7.0);
                let number = self.label(
                    &pick.to_string(),
                    9.5,
                    Weight::Bold,
                    0x000000,
                    rect(0.0, 0.0, 14.0, 13.0),
                );
                number.setAlignment(NSTextAlignment::Center);
                badge.addSubview(&number);
                view.addSubview(&badge);
            }
            right -= 6.0;
        }
        let text_w = right - TEXT_X - 4.0;
        self.name_line(&view, row, rect(TEXT_X, name_y, text_w, 17.0));
        // The status shares the title's line, flush right. It gets up to
        // half the line and is cut at its end; the title takes the rest.
        let line_y = name_y - 1.0 - 16.0;
        let status_w =
            (text_width(&row.status, &self.font(12.0, Weight::Regular)) + 6.0).min(text_w / 2.0);
        let status = self.label(
            &row.status,
            12.0,
            Weight::Regular,
            if row.tone == Tone::Clay {
                p.waiting_text
            } else {
                p.secondary
            },
            rect(TEXT_X + text_w - status_w, line_y, status_w, 16.0),
        );
        status.setAlignment(NSTextAlignment::Right);
        view.addSubview(&status);
        view.addSubview(&self.label(
            &row.title,
            12.0,
            Weight::Regular,
            p.secondary,
            rect(
                TEXT_X - 2.0,
                line_y,
                (text_w - status_w - 6.0).max(0.0),
                16.0,
            ),
        ));
        if shows_quiet(row) {
            self.quiet_line(&view, row, rect(TEXT_X, line_y - 2.0 - 14.0, text_w, 14.0));
        }

        let mut top = h - head;
        let cut = detail.as_ref().is_some_and(|detail| detail.too_long);
        let inline = detail.as_ref().is_some_and(|d| d.inline);
        let box_h = self.ask_height(row, detail.as_ref().map_or(0.0, |d| d.height), inline);
        if box_h > 0.0 {
            let bw = w - 20.0;
            let inner = box_h - 10.0;
            let ask_box = self.box_view(
                rect(10.0, top - inner, bw, inner),
                p.well,
                8.0_f64.min(p.row_radius),
            );
            let mut b = BOX_PAD;
            match (&row.approval, &row.ask) {
                (Some(_), _) if inline => {
                    self.answer_buttons(&ask_box, row, cut, bw, b);
                    b += (28.0 - 17.0) / 2.0;
                }
                (Some(approval), Some(ask)) => {
                    self.ask_bar(&ask_box, row, ask, approval, cut, bw, b)
                }
                (Some(approval), None) => self.allow_bar(&ask_box, row, approval, cut, bw, b),
                (None, _) => {}
            }
            if row.approval.is_some() && !inline {
                b += self.bar_height(row) + 6.0;
            }
            if let Some(loses) = &row.loses {
                ask_box.addSubview(&self.label(
                    loses,
                    11.5,
                    Weight::Regular,
                    p.waiting_text,
                    rect(8.0, b, bw - 16.0, BOX_LINE),
                ));
                b += BOX_LINE + 6.0;
            }
            if let Some(detail) = detail {
                if let Some(lane) = self.lane(row) {
                    let lane_label = self.label(
                        lane,
                        HEADING_SIZE,
                        Weight::Semibold,
                        if row.loses.is_some() {
                            p.waiting_text
                        } else {
                            p.secondary
                        },
                        rect(8.0, b + detail.height - 15.0, LANE_MAX, 14.0),
                    );
                    self.hint(
                        &lane_label,
                        "Guard's lane for this call: what kind of thing it does. Settings › Guard says what each lane may do alone.",
                    );
                    ask_box.addSubview(&lane_label);
                }
                let x = self.command_x(row);
                // No wider than the command: over Deny and Allow beside it, it
                // would take their clicks.
                let text = detail.view.frame();
                let holder = NSView::initWithFrame(
                    NSView::alloc(self.mtm),
                    rect(
                        x - 8.0,
                        b - 4.0,
                        text.origin.x + text.size.width,
                        detail.height + 8.0,
                    ),
                );
                holder.addSubview(&detail.view);
                ask_box.addSubview(&holder);
            }
            view.addSubview(&ask_box);
            top -= box_h;
        }
        if let Some(run) = row.run.as_ref().filter(|_| row.approval.is_none()) {
            let mut buttons: Vec<(&str, Sel, &str)> = Vec::new();
            if run.running {
                buttons.push((
                    "Stop",
                    sel!(runStop:),
                    "End the run. What it changed stays, on its branch if it has one.",
                ));
            }
            buttons.push((
                "Continue in Terminal",
                sel!(runTerminal:),
                "Open Terminal in its folder and resume this session there.",
            ));
            buttons.push((
                "Open in VS Code",
                sel!(runVsCode:),
                "Open its folder in VS Code.",
            ));
            buttons.push(if run.branch.is_some() {
                (
                    "Show the branch",
                    sel!(runReveal:),
                    "Show its worktree in Finder.",
                )
            } else {
                (
                    "Show the folder",
                    sel!(runReveal:),
                    "Show its folder in Finder.",
                )
            });
            let font = self.font(11.5, Weight::Semibold);
            let mut x = TEXT_X;
            for (title, action, hint) in buttons {
                let bw = text_width(title, &font) + 18.0;
                if x + bw > w - 10.0 {
                    break;
                }
                let button = self.pill_button(
                    title,
                    action,
                    Some(p.raised.into()),
                    p.primary,
                    rect(x, top - 24.0, bw, 24.0),
                );
                button.setFont(Some(&font));
                mark(&button, &row.id, None);
                self.hint(&button, hint);
                view.addSubview(&button);
                x += bw + 6.0;
            }
            top -= RUN_BAR;
        }
        if row.expanded {
            let height = expansion_height(row);
            self.expansion(
                &view,
                row,
                rect(TEXT_X, top - height, w - TEXT_X - 12.0, height),
            );
        }
        view
    }

    /// Guard's lane for a request, when there's one to show.
    fn lane<'a>(&self, row: &'a RowView) -> Option<&'a str> {
        row.guard.as_deref().filter(|_| row.ask.is_none())
    }

    /// Where a request's command starts in its box: after the lane.
    fn command_x(&self, row: &RowView) -> CGFloat {
        match self.lane(row) {
            Some(lane) => 8.0 + self.heading_width(lane).min(LANE_MAX) + 6.0,
            None => 8.0,
        }
    }

    /// How wide a row's command or question wraps.
    fn detail_width(&self, row: &RowView, width: CGFloat) -> CGFloat {
        width - 20.0 - self.command_x(row) - 8.0
    }

    /// Allow and Deny under a request, with Always between them when it's
    /// offered, and how long the notch can still answer on the left.
    fn allow_bar(
        &self,
        ask_box: &NSView,
        row: &RowView,
        approval: &ApprovalView,
        cut: bool,
        bw: CGFloat,
        b: CGFloat,
    ) {
        let x = self.answer_buttons(ask_box, row, cut, bw, b);
        match &row.covers {
            Some(covers) if !cut => {
                let label = self.label(
                    covers,
                    11.5,
                    Weight::Regular,
                    self.palette.secondary,
                    rect(8.0, b + 6.0, (x - 16.0).max(0.0), 15.0),
                );
                label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                self.hint(&label, covers);
                ask_box.addSubview(&label);
            }
            _ => self.time_left(ask_box, approval, cut, b, x - 8.0),
        }
    }

    /// Deny, Always when it's offered, and Allow, from the right edge in.
    /// Where they start, for what goes on their left.
    fn answer_buttons(
        &self,
        ask_box: &NSView,
        row: &RowView,
        cut: bool,
        bw: CGFloat,
        b: CGFloat,
    ) -> CGFloat {
        let p = self.palette;
        let font = self.font(12.5, Weight::Semibold);
        let mut x = bw - 8.0;
        // Deny is safe whatever the command says; Allow only for what
        // you can read.
        if !cut {
            let title = "Allow";
            let allow_w = text_width(title, &font) + 26.0;
            x -= allow_w;
            let allow = self.pill_button(
                title,
                sel!(allow:),
                Some(p.allow),
                p.allow_text,
                rect(x, b, allow_w, 28.0),
            );
            allow.setFont(Some(&font));
            mark(&allow, &row.id, row.request);
            self.hint(&allow, "Let it do this, once.");
            ask_box.addSubview(&allow);
            x -= 6.0;
            if let Some(rule) = &row.always {
                let title = format!("Always: {rule}");
                let always_w = (text_width(&title, &font) + 24.0).min(ALWAYS_MAX_WIDTH);
                x -= always_w;
                let always = self.pill_button(
                    &title,
                    sel!(allowAlways:),
                    Some(p.raised.into()),
                    p.primary,
                    rect(x, b, always_w, 28.0),
                );
                always.setFont(Some(&font));
                if let Some(cell) = always.cell() {
                    cell.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
                }
                mark(&always, &row.id, row.request);
                self.hint(
                    &always,
                    &format!(
                        "Allow, and save the rule {rule} so this project stops asking for it."
                    ),
                );
                ask_box.addSubview(&always);
                x -= 6.0;
            }
        }
        let deny_w = text_width("Deny", &font) + 18.0;
        x -= deny_w;
        let deny = self.pill_button(
            "Deny",
            sel!(deny:),
            None,
            p.secondary,
            rect(x, b, deny_w, 28.0),
        );
        deny.setFont(Some(&font));
        mark(&deny, &row.id, row.request);
        self.hint(
            &deny,
            "Tell it no. It carries on without this, or asks another way.",
        );
        ask_box.addSubview(&deny);
        x
    }

    /// Room Deny and Allow take beside a one-line command, when nothing
    /// else needs the bar under it: no Always, nothing it would also allow
    /// or can't undo.
    fn inline_answer(&self, row: &RowView) -> Option<CGFloat> {
        if row.approval.is_none()
            || row.ask.is_some()
            || row.always.is_some()
            || row.covers.is_some()
            || row.loses.is_some()
        {
            return None;
        }
        let font = self.font(12.5, Weight::Semibold);
        Some(text_width("Deny", &font) + 18.0 + 6.0 + text_width("Allow", &font) + 26.0 + 8.0)
    }

    /// The ring of `time_left`, unless the request dropped down: that has
    /// the drop-down's own timer.
    fn answer_ring(&self, ask_box: &NSView, approval: &ApprovalView, b: CGFloat) {
        if !approval.left.is_empty() {
            ask_box.addSubview(&self.countdown_ring(
                approval.fraction,
                approval.seconds,
                rect(8.0, b + 7.0, 14.0, 14.0),
            ));
        }
    }

    /// How long the notch can still answer: the ring runs down by itself.
    fn time_left(
        &self,
        ask_box: &NSView,
        approval: &ApprovalView,
        cut: bool,
        b: CGFloat,
        end: CGFloat,
    ) {
        let p = self.palette;
        self.answer_ring(ask_box, approval, b);
        let left = approval.left.as_str();
        let x = if left.is_empty() { 8.0 } else { 26.0 };
        let text = join(&[left, if cut { TOO_LONG } else { "" }]);
        let label = self.label(
            &text,
            11.5,
            Weight::Regular,
            p.secondary,
            rect(x, b + 6.0, (end - x).max(0.0), 15.0),
        );
        self.hint(
            &label,
            "How long Peal can still answer this. After that, answer it where the session runs.",
        );
        ask_box.addSubview(&label);
    }

    /// The quiet third line: each piece explains itself on hover; plan
    /// progress carries a short bar.
    fn quiet_line(&self, view: &NSView, row: &RowView, frame: CGRect) {
        let p = self.palette;
        let font = self.font(11.0, Weight::Regular);
        let end = frame.origin.x + frame.size.width;
        let mut x = frame.origin.x;
        let dot_w = text_width(" · ", &font);
        for (i, part) in row.quiet.iter().enumerate() {
            if i > 0 {
                if end - x < dot_w + 30.0 {
                    break;
                }
                view.addSubview(&self.label(
                    " · ",
                    11.0,
                    Weight::Regular,
                    p.done,
                    rect(x - 2.0, frame.origin.y, dot_w + 4.0, 14.0),
                ));
                x += dot_w;
            }
            let room = end - x;
            if room < 30.0 {
                break;
            }
            if let Some(lines) = part.lines {
                let lines = self.lines_changed(lines, &part.hint);
                lines.setFrameOrigin(CGPoint::new(x, frame.origin.y));
                x += lines.frame().size.width;
                view.addSubview(&lines);
                continue;
            }
            let text_w = (text_width(&part.text, &font) + 2.0).min(room);
            let label = self.label(
                &part.text,
                11.0,
                Weight::Regular,
                p.done,
                rect(x - 2.0, frame.origin.y, text_w + 4.0, 14.0),
            );
            self.hint(&label, &part.hint);
            view.addSubview(&label);
            x += text_w;
            if let Some(fraction) = part.bar
                && end - x > 50.0
            {
                view.addSubview(&self.bar(
                    fraction,
                    p.working,
                    rect(x + 5.0, frame.origin.y + 5.5, 40.0, 3.0),
                ));
                x += 50.0;
            }
        }
    }

    /// `+128 −41`, added and removed in their own colours, a side with none
    /// left out. Sized to fit, for its caller to place.
    fn lines_changed(&self, (added, removed): (usize, usize), hint: &str) -> Retained<NSView> {
        let p = self.palette;
        let font = self.font(11.0, Weight::Regular);
        let holder = NSView::initWithFrame(NSView::alloc(self.mtm), CGRect::ZERO);
        let mut x = 0.0;
        for (n, sign, color) in [(added, '+', p.added), (removed, '−', p.removed)] {
            if n == 0 {
                continue;
            }
            if x > 0.0 {
                x += 5.0;
            }
            let text = format!("{sign}{n}");
            let w = text_width(&text, &font);
            let frame = rect(x - 2.0, 0.0, w + 6.0, 14.0);
            holder.addSubview(&self.label(&text, 11.0, Weight::Regular, color, frame));
            x += w;
        }
        holder.setFrameSize(CGSize::new(x, 14.0));
        self.hint(&holder, hint);
        holder
    }

    /// A round button beside a row's text: the moon or the arrow. Lit, it
    /// takes Allow's fill.
    fn act_button(
        &self,
        symbol: &str,
        description: &str,
        action: Sel,
        on: bool,
        frame: CGRect,
    ) -> Retained<PealButton> {
        let p = self.palette;
        let button = self.symbol_button(
            symbol,
            description,
            action,
            if on { p.allow_text } else { p.working_text },
            frame,
        );
        if let Some(image) = button.image() {
            let config =
                NSImageSymbolConfiguration::configurationWithPointSize_weight(12.0, unsafe {
                    NSFontWeightSemibold
                });
            button.setImage(image.imageWithSymbolConfiguration(&config).as_deref());
        }
        button.setWantsLayer(true);
        if let Some(layer) = button.layer() {
            let fill = match (on, p.allow) {
                (true, Paint::Fill(fill)) => cg(fill),
                (true, Paint::SystemAccent) => accent_color(),
                (false, _) => cg(p.chip),
            };
            layer.setBackgroundColor(Some(&fill));
            layer.setCornerRadius(frame.size.height / 2.0);
        }
        button
    }

    /// A question's options, one button each, with Back, Next and the time
    /// left under them; or a plan's three answers. In the request's box,
    /// from `b` up.
    #[allow(clippy::too_many_arguments)]
    fn ask_bar(
        &self,
        ask_box: &NSView,
        row: &RowView,
        ask: &Ask,
        approval: &ApprovalView,
        cut: bool,
        bw: CGFloat,
        b: CGFloat,
    ) {
        let p = self.palette;
        let right = bw - 8.0;
        let font = self.font(12.5, Weight::Semibold);
        match ask {
            Ask::Questions(questions) => {
                let state = self.answering_of(&row.id, row.request, questions.len());
                let question = &questions[state.step];
                let picked = &state.picked[state.step];
                let text_x: CGFloat = if approval.left.is_empty() { 8.0 } else { 26.0 };
                let mut x = right;
                if question.multi || !picked.is_empty() {
                    let last = state.step + 1 == questions.len();
                    let title = match (last, self.keyboard) {
                        (true, true) => "Send  ↩",
                        (true, false) => "Send",
                        (false, true) => "Next  ↩",
                        (false, false) => "Next",
                    };
                    let next_w = text_width(title, &font) + 24.0;
                    let ready = !picked.is_empty();
                    x -= next_w;
                    let next = self.pill_button(
                        title,
                        sel!(questionNext:),
                        Some(if ready { p.allow } else { p.raised.into() }),
                        if ready { p.allow_text } else { p.secondary },
                        rect(x, b, next_w, 28.0),
                    );
                    next.setFont(Some(&font));
                    next.setEnabled(ready);
                    mark(&next, &row.id, row.request);
                    ask_box.addSubview(&next);
                    x -= 6.0;
                }
                if state.step > 0 {
                    let back_w = text_width("Back", &font) + 18.0;
                    x -= back_w;
                    let back = self.pill_button(
                        "Back",
                        sel!(questionBack:),
                        None,
                        p.secondary,
                        rect(x, b, back_w, 28.0),
                    );
                    back.setFont(Some(&font));
                    mark(&back, &row.id, row.request);
                    ask_box.addSubview(&back);
                    x -= 6.0;
                }
                self.answer_ring(ask_box, approval, b);
                let left = approval.left.as_str();
                let hint = match (questions.len(), question.multi) {
                    (1, false) => join(&[left, "or answer in the session"]),
                    (1, true) => join(&[left, "pick any, then send"]),
                    (n, multi) => {
                        let step = format!("{} of {n}", state.step + 1);
                        let any = if multi { "pick any" } else { "" };
                        join(&[&step, &question.header, any, left])
                    }
                };
                ask_box.addSubview(&self.label(
                    &hint,
                    11.5,
                    Weight::Regular,
                    p.secondary,
                    rect(text_x, b + 6.0, (x - 6.0 - text_x).max(0.0), 15.0),
                ));
                let mut y = b + QUESTION_FOOT;
                let option_font = self.font(12.5, Weight::Semibold);
                for (index, (label, description)) in question.options.iter().enumerate().rev() {
                    let chosen = picked.contains(&index);
                    // A left-aligned button title starts at its edge.
                    let lead = if chosen { " ✓ " } else { "   " };
                    let number = if index < 4 && self.keyboard {
                        format!("{}  ", index + 1)
                    } else {
                        String::new()
                    };
                    let title = if description.is_empty() {
                        format!("{lead}{number}{label}")
                    } else {
                        format!("{lead}{number}{label}  ·  {description}")
                    };
                    let option = self.pill_button(
                        &title,
                        sel!(answerQuestion:),
                        Some(Paint::from(if chosen { p.raised } else { p.chip })),
                        p.primary,
                        rect(8.0, y, right - 8.0, OPTION_HEIGHT),
                    );
                    option.setFont(Some(&option_font));
                    option.setAlignment(NSTextAlignment::Left);
                    if let Some(layer) = option.layer() {
                        layer.setCornerRadius(8.0_f64.min(p.row_radius));
                    }
                    if let Some(cell) = option.cell() {
                        cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                    }
                    if !description.is_empty() {
                        self.hint(&option, &format!("{label}: {description}"));
                    }
                    option.setTag(index as isize);
                    mark(&option, &row.id, row.request);
                    ask_box.addSubview(&option);
                    y += OPTION_HEIGHT + OPTION_GAP;
                }
            }
            Ask::Plan(_) => {
                let mut x = right;
                let buttons: [(&str, Sel, Option<Paint>, u32, &str); 3] = [
                    (
                        if self.keyboard {
                            "Approve  ↩"
                        } else {
                            "Approve"
                        },
                        sel!(allow:),
                        Some(p.allow),
                        p.allow_text,
                        "Start on the plan, asking before each edit as before.",
                    ),
                    (
                        "Approve, accept edits",
                        sel!(approveAcceptEdits:),
                        Some(p.raised.into()),
                        p.primary,
                        "Start on the plan, and let it edit files without asking.",
                    ),
                    (
                        "Keep planning",
                        sel!(keepPlanning:),
                        None,
                        p.secondary,
                        "Send it back to plan more. Say what to change in the session.",
                    ),
                ];
                // Keep planning is safe whatever the plan says; approve only
                // what you can read.
                let offered = if cut { &buttons[2..] } else { &buttons[..] };
                for &(title, action, fill, tint, hint) in offered {
                    let button_w = text_width(title, &font) + 22.0;
                    x -= button_w;
                    if x < 26.0 {
                        break;
                    }
                    let button =
                        self.pill_button(title, action, fill, tint, rect(x, b, button_w, 28.0));
                    button.setFont(Some(&font));
                    mark(&button, &row.id, row.request);
                    self.hint(&button, hint);
                    ask_box.addSubview(&button);
                    x -= 6.0;
                }
                if cut {
                    self.time_left(ask_box, approval, cut, b, x - 8.0);
                } else {
                    self.answer_ring(ask_box, approval, b);
                }
            }
        }
    }

    /// How tall the answering line of a request is: Allow and Deny, a
    /// plan's answers, or a question's options over its footer.
    fn bar_height(&self, row: &RowView) -> CGFloat {
        match &row.ask {
            Some(Ask::Questions(questions)) => {
                let options = questions
                    .get(self.question_step(row))
                    .or(questions.last())
                    .map_or(0, |question| question.options.len());
                QUESTION_FOOT + (OPTION_HEIGHT + OPTION_GAP) * options as CGFloat - OPTION_GAP
            }
            _ => 28.0,
        }
    }

    /// The request's box: what it asks on top, then Always' reach and what
    /// can't be undone, then the answers.
    fn ask_height(&self, row: &RowView, detail: CGFloat, inline: bool) -> CGFloat {
        if inline {
            return BOX_PAD * 2.0 + 28.0 + 10.0;
        }
        let mut items: Vec<CGFloat> = Vec::new();
        if row.approval.is_some() {
            items.push(self.bar_height(row));
        }
        items.extend(row.loses.iter().map(|_| BOX_LINE));
        if detail > 0.0 {
            items.push(detail);
        }
        if items.is_empty() {
            return 0.0;
        }
        BOX_PAD * 2.0 + items.iter().sum::<CGFloat>() + 6.0 * (items.len() - 1) as CGFloat + 10.0
    }

    fn row_height(&self, row: &RowView, detail: CGFloat, inline: bool) -> CGFloat {
        if row.compact {
            return COMPACT_ROW;
        }
        head_height(row)
            + self.ask_height(row, detail, inline)
            + run_bar_height(row)
            + expansion_height(row)
    }

    /// A finished session on one line: its dot, bright until you've seen it,
    /// the name, the title, the lines it changed and how long ago. The whole
    /// row opens it.
    fn compact_row(&self, view: &NSView, row: &RowView, w: CGFloat, h: CGFloat) {
        let p = self.palette;
        let mid = h / 2.0;
        view.addSubview(&self.mark_view(row.tone, rect(12.0, mid - DOT / 2.0, DOT, DOT)));
        let x = TEXT_X;
        let status_font = self.font(12.0, Weight::Regular);
        let status_w = (text_width(&row.status, &status_font) + 6.0).min((w - x) / 2.0);
        let status = self.label(
            &row.status,
            12.0,
            Weight::Regular,
            p.done,
            rect(w - 12.0 - status_w, mid - 8.0, status_w, 16.0),
        );
        status.setAlignment(NSTextAlignment::Right);
        view.addSubview(&status);
        let mut room = w - 12.0 - status_w - 10.0 - x;
        for part in &row.quiet {
            let Some(lines) = part.lines else { continue };
            let lines = self.lines_changed(lines, &part.hint);
            let lines_w = lines.frame().size.width;
            lines.setFrameOrigin(CGPoint::new(x + room - lines_w, mid - 7.0));
            view.addSubview(&lines);
            room -= lines_w + 10.0;
        }
        let name_w = (text_width(&row.name, &self.font(12.5, Weight::Semibold)) + 6.0).min(room);
        view.addSubview(&self.label(
            &row.name,
            12.5,
            Weight::Semibold,
            if row.tone == Tone::Fresh {
                p.primary
            } else {
                p.secondary
            },
            rect(x - 2.0, mid - 8.0, name_w, 16.0),
        ));
        let title_x = x + name_w + 6.0;
        if room - name_w > 40.0 {
            view.addSubview(&self.label(
                &row.title,
                12.0,
                Weight::Regular,
                p.secondary,
                rect(title_x, mid - 8.0, x + room - title_x, 16.0),
            ));
        }
    }

    /// The name, then the model with its context ring, or a run's branch.
    /// The panel never widens: the chips keep their size and the name is
    /// cut short; if even they don't fit, they go.
    fn name_line(&self, view: &NSView, row: &RowView, frame: CGRect) {
        let p = self.palette;
        let font = self.font(10.5, Weight::Semibold);
        let mono = NSFont::monospacedSystemFontOfSize_weight(10.5, unsafe { NSFontWeightSemibold });
        let branch = row.run.as_ref().and_then(|run| run.branch.as_deref());
        // A run's branch says more than its model.
        let chip: Option<(&str, bool)> = match (branch, &row.model) {
            (Some(branch), _) => Some((branch, true)),
            (None, Some(model)) if !row.short => Some((model.as_str(), false)),
            _ => None,
        };
        let chip = chip.map(|(text, is_branch)| {
            let ring = if is_branch || row.context.is_none() {
                0.0
            } else {
                CONTEXT_RING + 4.0
            };
            let text_w = text_width(text, if is_branch { &mono } else { &font });
            (text, is_branch, ring, 6.0 + ring + text_w + 6.0)
        });
        let chip = chip.filter(|(.., width)| frame.size.width - width - 6.0 >= 60.0);
        let room = frame.size.width - chip.map_or(0.0, |(.., width)| width + 6.0);
        // A label pads its text by a few points each side.
        let name_w = (text_width(&row.name, &self.font(13.0, Weight::Semibold)) + 6.0).min(room);
        view.addSubview(&self.label(
            &row.name,
            13.0,
            Weight::Semibold,
            p.primary,
            rect(
                frame.origin.x - 2.0,
                frame.origin.y,
                name_w,
                frame.size.height,
            ),
        ));
        let Some((text, is_branch, ring, width)) = chip else {
            return;
        };
        let x = frame.origin.x + name_w + 2.0;
        let y = frame.origin.y + (frame.size.height - CHIP_HEIGHT) / 2.0;
        let fill = if is_branch {
            Fill {
                rgb: BRANCH_FILL,
                alpha: 1.0,
            }
        } else {
            p.chip
        };
        let chip = self.box_view(rect(x, y, width, CHIP_HEIGHT), fill, 5.0);
        if ring > 0.0
            && let Some((share, tip)) = &row.context
        {
            // Clay once it's close to compacting.
            let color = if *share >= self.config.warnings.clay() {
                p.waiting
            } else {
                p.working_text
            };
            let ring_y = (CHIP_HEIGHT - CONTEXT_RING) / 2.0;
            chip.addSubview(&self.ring(
                *share,
                0.0,
                color,
                rect(6.0, ring_y, CONTEXT_RING, CONTEXT_RING),
            ));
            self.hint(
                &chip,
                &format!("{tip}. The ring fills as the conversation grows; clay means it will compact soon."),
            );
        } else if is_branch {
            self.hint(
                &chip,
                "The branch this run works on, in a worktree of its own.",
            );
        }
        let label = self.label(
            text,
            10.5,
            Weight::Semibold,
            if is_branch {
                BRANCH_TEXT
            } else {
                p.working_text
            },
            rect(6.0 + ring - 2.0, 1.5, width - 6.0 - ring - 2.0, 14.0),
        );
        if is_branch {
            label.setFont(Some(&mono));
        }
        chip.addSubview(&label);
        view.addSubview(&chip);
    }

    /// A session's status mark. Clay with a halo waits on you, a turning arc
    /// works, a whole ring has only background work left; a bright dot is
    /// done and news to you, a grey one seen, and a hollow one stopped.
    fn mark_view(&self, tone: Tone, frame: CGRect) -> Retained<NSView> {
        let p = self.palette;
        let view = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
        let root = CALayer::new();
        view.setLayer(Some(&root));
        view.setWantsLayer(true);
        let layer = CALayer::new();
        layer.setFrame(rect(0.0, 0.0, DOT, DOT));
        layer.setCornerRadius(DOT / 2.0);
        let ring = |color: Fill| {
            layer.setBorderWidth(1.5);
            layer.setBorderColor(Some(&cg(color)));
        };
        match tone {
            Tone::Clay => {
                layer.setBackgroundColor(Some(&rgb(p.waiting)));
                root.addSublayer(&halo(p.waiting));
            }
            Tone::Background => ring(p.working.into()),
            Tone::Stopped => ring(p.done.into()),
            Tone::Fresh => layer.setBackgroundColor(Some(&rgb(p.primary))),
            Tone::Grey => layer.setBackgroundColor(Some(&rgb(p.done))),
            Tone::Green => {
                ring(Fill {
                    rgb: p.working,
                    alpha: 0.28,
                });
                let arc = arc_layer();
                arc.setStrokeColor(Some(&rgb(p.working)));
                if reduce_motion() {
                    // Still, and short of the whole ring background work has.
                    arc.setStrokeEnd(0.6);
                } else {
                    arc.setStrokeEnd(0.25);
                    spin(&layer);
                }
                layer.addSublayer(&arc);
            }
        }
        root.addSublayer(&layer);
        view
    }

    fn music_tab(
        &mut self,
        content: &NSView,
        music: Option<&MusicView>,
        left: CGFloat,
        width: CGFloat,
        y: CGFloat,
    ) -> CGFloat {
        let Some(music) = music else {
            let p = self.palette;
            let height = 22.0 + 44.0 + 8.0 + 18.0 + 8.0 + 15.0 + 8.0 + 28.0 + 22.0;
            let card = self.card(rect(left, y - height, width, height));
            let mut top = height - 22.0 - 44.0;
            let note = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("music.note"),
                None,
            );
            let well = self.box_view(rect((width - 44.0) / 2.0, top, 44.0, 44.0), p.chip, 10.0);
            let icon = NSImageView::initWithFrame(
                NSImageView::alloc(self.mtm),
                rect(12.0, 12.0, 20.0, 20.0),
            );
            icon.setImage(note.as_deref());
            icon.setContentTintColor(Some(&ns_color(p.secondary)));
            well.addSubview(&icon);
            card.addSubview(&well);
            let centered = |label: Retained<NSTextField>| {
                label.setAlignment(NSTextAlignment::Center);
                card.addSubview(&label);
            };
            top -= 8.0 + 18.0;
            centered(self.label(
                "Spotify isn't open",
                13.5,
                Weight::Semibold,
                p.primary,
                rect(0.0, top, width, 18.0),
            ));
            top -= 8.0 + 15.0;
            centered(self.label(
                "Start something there and it shows here, with art in the wing.",
                11.5,
                Weight::Regular,
                p.secondary,
                rect(0.0, top, width, 15.0),
            ));
            top -= 8.0 + 28.0;
            let title = "Open Spotify";
            let w = text_width(title, &self.font(12.5, Weight::Semibold)) + 24.0;
            let button = self.pill_button(
                title,
                sel!(openSpotify:),
                Some(p.chip.into()),
                p.primary,
                rect((width - w) / 2.0, top, w, 28.0),
            );
            button.setFont(Some(&self.font(12.5, Weight::Semibold)));
            card.addSubview(&button);
            content.addSubview(&card);
            return y - height - 8.0;
        };
        let p = self.palette;
        let card = self.card(rect(left, y - 108.0, width, 108.0));
        let art = music.art.as_deref().and_then(image);
        card.addSubview(&self.image_view(art.as_deref(), rect(12.0, 12.0, 84.0, 84.0), 12.0));
        let open = self.new_button("", sel!(openSpotify:), rect(12.0, 12.0, 84.0, 84.0));
        open.setBordered(false);
        self.name(&open, "Open Spotify");
        self.hint(&open, "Open Spotify");
        card.addSubview(&open);

        let (play, play_label) = if music.playing {
            ("pause.fill", "Pause")
        } else {
            ("play.fill", "Play")
        };
        let controls = width - 12.0 - (34.0 + 8.0 + 42.0 + 8.0 + 34.0);
        for (symbol, label, action, x, size, big) in [
            (
                "backward.fill",
                "Previous track",
                sel!(previousTrack:),
                controls,
                34.0,
                false,
            ),
            (
                play,
                play_label,
                sel!(playPause:),
                controls + 42.0,
                42.0,
                true,
            ),
            (
                "forward.fill",
                "Next track",
                sel!(nextTrack:),
                controls + 92.0,
                34.0,
                false,
            ),
        ] {
            let frame = rect(x, 54.0 - size / 2.0, size, size);
            let disc = self.box_view(
                frame,
                if big {
                    Fill {
                        rgb: p.primary,
                        alpha: 1.0,
                    }
                } else {
                    p.chip
                },
                size / 2.0,
            );
            let button = self.symbol_button(
                symbol,
                label,
                action,
                if big { 0x000000 } else { p.primary },
                rect(0.0, 0.0, size, size),
            );
            rounded(&button, size / 2.0);
            disc.addSubview(&button);
            card.addSubview(&disc);
        }

        let x = 12.0 + 84.0 + 14.0;
        let w = controls - 14.0 - x;
        card.addSubview(&self.label(
            &music.name,
            15.0,
            Weight::Semibold,
            p.primary,
            rect(x, 68.0, w, 18.0),
        ));
        card.addSubview(&self.label(
            &music.byline,
            11.5,
            Weight::Regular,
            p.secondary,
            rect(x, 53.0, w, 15.0),
        ));

        let track = NSView::initWithFrame(NSView::alloc(self.mtm), rect(x, 43.0, w, 4.0));
        let base = CALayer::new();
        base.setBackgroundColor(Some(&cg(p.chip)));
        base.setCornerRadius(2.0);
        base.setMasksToBounds(true);
        track.setLayer(Some(&base));
        track.setWantsLayer(true);
        let fill = CALayer::new();
        fill.setBackgroundColor(Some(&rgb(p.code)));
        fill.setCornerRadius(2.0);
        fill.setAnchorPoint(CGPoint::new(0.0, 0.5));
        fill.setFrame(rect(0.0, 0.0, w * music.fraction, 4.0));
        if let Some(remaining) = music.remaining.filter(|r| *r > 0.0) {
            // One animation for the rest of the track: no per-second updates.
            let grow =
                CABasicAnimation::animationWithKeyPath(Some(ns_string!("bounds.size.width")));
            unsafe {
                grow.setFromValue(Some(NSNumber::new_f64(w * music.fraction).as_ref()));
                grow.setToValue(Some(NSNumber::new_f64(w).as_ref()));
            }
            grow.setDuration(remaining);
            fill.setBounds(rect(0.0, 0.0, w, 4.0));
            fill.addAnimation_forKey(&grow, Some(ns_string!("progress")));
        }
        base.addSublayer(&fill);
        card.addSubview(&track);

        let elapsed = self.label(
            &music.elapsed,
            11.5,
            Weight::Regular,
            p.secondary,
            rect(x, 22.0, 60.0, 15.0),
        );
        card.addSubview(&elapsed);
        let total = self.label(
            &music.total,
            11.5,
            Weight::Regular,
            p.secondary,
            rect(x + w - 60.0, 22.0, 60.0, 15.0),
        );
        total.setAlignment(NSTextAlignment::Right);
        card.addSubview(&total);
        content.addSubview(&card);
        if music.playing {
            let position = self
                .panel_model
                .music
                .as_ref()
                .map(|m| m.track.position)
                .unwrap_or_default();
            self.elapsed = Some((elapsed, position, Instant::now()));
            self.tick = token();
            self.after(Duration::from_secs(1), Event::Tick(self.tick));
        }
        y - 108.0 - 8.0
    }

    /// Keeps the elapsed time counting while the player is open, without
    /// rebuilding anything.
    fn update_elapsed(&mut self, tick: u64) {
        if tick != self.tick || self.mode != Mode::Open(Tab::Music) {
            return;
        }
        if let Some((label, position, since)) = &self.elapsed {
            let secs = (*position + since.elapsed()).as_secs();
            label.setStringValue(&NSString::from_str(&format!(
                "{}:{:02}",
                secs / 60,
                secs % 60
            )));
            self.after(Duration::from_secs(1), Event::Tick(tick));
        }
    }

    /// The board from the settings mock-up, in native controls: sources,
    /// how it opens, Claude Code's switches, sounds, and screens without a
    /// notch. Every control writes through [`Notch::change`].
    /// The title, General / Guard, and Done: the same on both pages.
    fn settings_header(&self, content: &NSView, left: CGFloat, width: CGFloat, y: CGFloat) {
        let p = self.palette;
        let track = NSView::initWithFrame(NSView::alloc(self.mtm), CGRect::ZERO);
        let mut x = 2.0;
        for (page, title) in SETTINGS_PAGES.into_iter().enumerate() {
            let tab = self.tab(
                title,
                sel!(pickSettingsPage:),
                page == self.settings_page,
                None,
                false,
                CGPoint::new(x, 2.0),
            );
            if let Some(button) = tab.subviews().lastObject()
                && let Ok(button) = button.downcast::<NSControl>()
            {
                button.setTag(page as isize);
            }
            let w = tab.frame().size.width;
            track.addSubview(&tab);
            // A gold dot on About while a new version waits there.
            if page == ABOUT_PAGE && self.update.is_some() {
                track.addSubview(&self.box_view(rect(x + w - 9.0, 20.0, 6.0, 6.0), QUESTION, 3.0));
            }
            x += w;
        }
        // Six tabs leave room for the title only in some fonts: it's the
        // first thing to go.
        let room = width - 64.0 - 8.0;
        let track_x = if x + 2.0 <= room - 82.0 {
            content.addSubview(&self.label(
                "Settings",
                13.0,
                Weight::Bold,
                p.primary,
                rect(left + 4.0, y + 5.0, 100.0, 18.0),
            ));
            left + 82.0
        } else {
            left
        };
        track.setFrame(rect(track_x, y - 2.0, x + 2.0, 32.0));
        content.addSubview(&track);
        let done = self.pill_button(
            "Done",
            sel!(doneSettings:),
            Some(self.palette.raised.into()),
            self.palette.primary,
            rect(left + width - 64.0, y, 64.0, 28.0),
        );
        round(&done);
        content.addSubview(&done);
    }

    /// One row per lane: what falls in it, and what Allow does there.
    fn guard_view(&self) -> (Retained<NSView>, CGFloat) {
        let p = self.palette;
        let content = self.blank_canvas();
        let left = EAR + 16.0;
        let width = PANEL_WIDTH - 32.0;
        let mut y = CANVAS_HEIGHT - self.height - 8.0 - 28.0;
        self.settings_header(&content, left, width, y);

        y -= 28.0;
        content.addSubview(&self.section(
            "When a request reaches the notch",
            rect(left + 4.0, y, width, 14.0),
        ));
        let row_height = 56.0;
        let lanes_height = row_height * Lane::ALL.len() as CGFloat;
        y -= 8.0 + lanes_height;
        let lanes = self.card(rect(left, y, width, lanes_height));
        for (i, lane) in Lane::ALL.into_iter().enumerate() {
            let row_y = lanes_height - (i + 1) as CGFloat * row_height;
            let examples = match lane {
                Lane::Looks => "Reading: ls, cat, grep, git status, Read",
                Lane::Builds => "In the project: cargo test, npm run, Edit",
                Lane::ReachesOut => "Network: curl, git push, npm install",
                Lane::CantUndo => "rm, git reset --hard, force push",
            };
            lanes.addSubview(&self.label(
                lane.label(),
                13.0,
                Weight::Bold,
                p.primary,
                rect(14.0, row_y + 28.0, 220.0, 17.0),
            ));
            lanes.addSubview(&self.label(
                examples,
                11.0,
                Weight::Regular,
                p.secondary,
                rect(14.0, row_y + 11.0, 300.0, 14.0),
            ));
            let rules = guard_rules(lane);
            let labels: Vec<&str> = rules
                .iter()
                .map(|rule| match rule {
                    Rule::Allow => "Allow",
                    Rule::Ask => "Ask",
                    Rule::TouchId => "Touch ID",
                })
                .collect();
            let current = self.config.guard.rule(Some(lane));
            let control_w = 64.0 * labels.len() as CGFloat;
            let control = self.segmented(
                &labels,
                rules.iter().position(|r| *r == current).unwrap_or(0),
                sel!(pickGuard:),
                rect(width - 14.0 - control_w, row_y + 15.0, control_w, 26.0),
            );
            control.setTag(i as isize);
            lanes.addSubview(&control);
            if i > 0 {
                lanes.addSubview(&self.box_view(
                    rect(14.0, row_y + row_height - 0.5, width - 28.0, 1.0),
                    p.border,
                    0.0,
                ));
            }
        }
        content.addSubview(&lanes);

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("In the row", rect(left + 4.0, y, width, 14.0)));
        y -= 8.0;
        let trace = self.switch_group(
            &[(
                Switch::GuardTrace,
                "Show what Guard allowed",
                "A count on each row; the list when you open it",
            )],
            width,
        );
        y -= trace.frame().size.height;
        trace.setFrameOrigin(CGPoint::new(left, y));
        content.addSubview(&trace);

        y -= 22.0;
        content.addSubview(&self.label(
            "Anything Guard can't read for sure always asks. Can't undo never allows on its own.",
            11.0,
            Weight::Regular,
            p.secondary,
            rect(left + 4.0, y, width - 8.0, 14.0),
        ));
        y -= 12.0;
        (content, CANVAS_HEIGHT - y + 14.0)
    }

    /// Slow commands: whether they're reported, after how long, with what
    /// sound, and which programs never are.
    fn commands_view(&self) -> (Retained<NSView>, CGFloat) {
        let p = self.palette;
        let content = self.blank_canvas();
        let left = EAR + 16.0;
        let width = PANEL_WIDTH - 32.0;
        let mut y = CANVAS_HEIGHT - self.height - 8.0 - 28.0;
        self.settings_header(&content, left, width, y);

        let hooked = shell_hooked();
        y -= 18.0;
        let row_h = 46.0;
        y -= 2.0 * row_h;
        let group = self.card(rect(left, y, width, 2.0 * row_h));
        content.addSubview(&group);
        let switch_x = width - 14.0 - 38.0;
        let row_y = |i: usize| (1 - i) as CGFloat * row_h;
        for i in 1..2 {
            group.addSubview(&self.box_view(
                rect(14.0, row_y(i) + row_h, width - 14.0, 1.0),
                p.border,
                0.0,
            ));
        }
        let text = |group: &NSView, i: usize, title: &str, detail: Option<&str>, w: CGFloat| {
            let title_y = if detail.is_some() { 23.0 } else { 15.0 };
            group.addSubview(&self.label(
                title,
                13.0,
                Weight::Regular,
                p.primary,
                rect(14.0, row_y(i) + title_y, w, 17.0),
            ));
            if let Some(detail) = detail {
                group.addSubview(&self.label(
                    detail,
                    11.0,
                    Weight::Regular,
                    p.secondary,
                    rect(14.0, row_y(i) + 8.0, w, 14.0),
                ));
            }
        };

        let (button, action, detail) = if hooked {
            (
                "Remove from zsh",
                sel!(removeShell:),
                "Added to ~/.zshrc · two marked lines",
            )
        } else {
            (
                "Add to zsh",
                sel!(addShell:),
                "Not in zsh yet. Add it, then open a new terminal window",
            )
        };
        let button_w = text_width(button, &self.font(12.0, Weight::Semibold)) + 24.0;
        let shell = self.pill_button(
            button,
            action,
            Some(p.raised.into()),
            p.primary,
            rect(switch_x - 18.0 - button_w, row_y(0) + 10.0, button_w, 26.0),
        );
        shell.setFont(Some(&self.font(12.0, Weight::Semibold)));
        self.hint(
            &shell,
            if hooked {
                "Takes Peal's two lines out of ~/.zshrc. Open terminals keep reporting until they close."
            } else {
                "Adds two marked lines to ~/.zshrc that tell Peal when a command ends. Nothing else in the file changes."
            },
        );
        group.addSubview(&shell);
        text(
            &group,
            0,
            "Slow commands",
            Some(detail),
            switch_x - 18.0 - button_w - 26.0,
        );
        group.addSubview(&self.switch(
            Switch::SlowCommands,
            "Slow commands",
            rect(switch_x, row_y(0) + 12.0, 38.0, 22.0),
        ));

        text(&group, 1, "Report after", None, 200.0);
        let after = config::SLOW_AFTER
            .iter()
            .position(|secs| *secs == self.config.commands.after_secs);
        let control = self.segmented(
            &["30 s", "1 min", "5 min"],
            after.unwrap_or(0),
            sel!(pickSlowAfter:),
            rect(width - 14.0 - 200.0, row_y(1) + 10.0, 200.0, 26.0),
        );
        // Another value set in the file: none of these is it.
        if after.is_none() {
            control.setSelectedSegment(-1);
        }
        self.hint(
            &control,
            "Only commands that ran at least this long arrive. Only while their terminal isn't in front; a click brings its tab back.",
        );
        group.addSubview(&control);

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Never report", rect(left + 4.0, y, width, 14.0)));
        y -= 8.0 + 40.0;
        content.addSubview(&self.card(rect(left, y, width, 40.0)));
        let field = NSTextField::initWithFrame(
            NSTextField::alloc(self.mtm),
            rect(left + 14.0, y + 11.0, width - 28.0, 18.0),
        );
        field.setEditable(true);
        field.setSelectable(true);
        field.setBezeled(false);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(
            12.0,
            unsafe { NSFontWeightRegular },
        )));
        field.setTextColor(Some(&ns_color(p.primary)));
        field.setStringValue(&NSString::from_str(&self.config.commands.ignore.join(", ")));
        if let Some(cell) = field.cell() {
            cell.setScrollable(true);
            cell.setSendsActionOnEndEditing(true);
        }
        let target: &AnyObject = &self.actions;
        unsafe { field.setTarget(Some(target)) };
        unsafe { field.setAction(Some(sel!(editIgnore:))) };
        self.name(&field, "Never report");
        content.addSubview(&field);
        y -= 20.0;
        content.addSubview(&self.label(
            "Programs you live in, such as an editor or ssh. Click the list to edit it.",
            11.0,
            Weight::Regular,
            p.secondary,
            rect(left + 4.0, y, width - 8.0, 14.0),
        ));
        y -= 12.0;
        (content, CANVAS_HEIGHT - y + 14.0)
    }

    /// General: what shows in the notch, and how. Nothing about Claude's
    /// behaviour: that's the next page.
    fn settings_view(&self) -> (Retained<NSView>, CGFloat) {
        let config = &self.config;
        let content = self.blank_canvas();
        let left = EAR + 16.0;
        let width = PANEL_WIDTH - 32.0;
        let column = (width - 10.0) / 2.0;
        let right = left + column + 10.0;
        let mut y = CANVAS_HEIGHT - self.height - 8.0 - 28.0;
        self.settings_header(&content, left, width, y);

        y -= 28.0;
        content.addSubview(&self.section("Show in the notch", rect(left + 4.0, y, width, 14.0)));
        let tile_height = 94.0;
        y -= 8.0 + tile_height;
        let tile_width = (width - 20.0) / 3.0;
        let music = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("music.note"),
            None,
        );
        let tiles = [
            (
                Switch::Claude,
                "Claude Code",
                "Terminal, VS Code, desktop",
                self.claude_glyph.clone(),
                "Sessions in any terminal, VS Code or the Claude desktop app: their requests, questions and plans.",
            ),
            (
                Switch::Spotify,
                "Spotify",
                "Art, meter, Music tab",
                music,
                "The album art and a meter on the closed notch, and the Music tab.",
            ),
            (
                Switch::Scripts,
                "Scripts",
                "peal notify",
                self.default_glyph.clone(),
                "Anything you run that calls peal notify: builds, deploys, your own scripts.",
            ),
        ];
        for (i, (switch, name, detail, glyph, hint)) in tiles.into_iter().enumerate() {
            let x = left + i as CGFloat * (tile_width + 10.0);
            let tile = self.card(rect(x, y, tile_width, tile_height));
            let icon = self.image_view(
                glyph.as_deref(),
                rect(12.0, tile_height - 12.0 - 32.0, 32.0, 32.0),
                8.0,
            );
            icon.setContentTintColor(Some(&ns_color(self.palette.primary)));
            tile.addSubview(&icon);
            tile.addSubview(&self.switch(
                switch,
                name,
                rect(
                    tile_width - 12.0 - 38.0,
                    tile_height - 12.0 - 22.0,
                    38.0,
                    22.0,
                ),
            ));
            tile.addSubview(&self.label(
                name,
                13.0,
                Weight::Bold,
                self.palette.primary,
                rect(12.0, 28.0, tile_width - 24.0, 17.0),
            ));
            tile.addSubview(&self.label(
                detail,
                11.0,
                Weight::Regular,
                self.palette.secondary,
                rect(12.0, 12.0, tile_width - 24.0, 14.0),
            ));
            self.hint(&tile, hint);
            if !switch.get(config) {
                tile.setAlphaValue(0.5);
            }
            content.addSubview(&tile);
        }

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Look", rect(left + 4.0, y, column, 14.0)));
        content.addSubview(&self.section("Opens when you", rect(right + 4.0, y, column, 14.0)));
        y -= 8.0;
        let look = self.card(rect(left, y - 84.0, column, 84.0));
        look.addSubview(&self.label(
            "Theme",
            13.0,
            Weight::Regular,
            self.palette.primary,
            rect(14.0, 52.0, 90.0, 17.0),
        ));
        look.addSubview(&self.theme_popup(rect(column - 14.0 - 140.0, 49.0, 140.0, 24.0)));
        look.addSubview(&self.box_view(
            rect(14.0, 42.0, column - 14.0, 1.0),
            self.palette.border,
            0.0,
        ));
        let allow_label = self.label(
            "Allow button",
            self.fitting("Allow button", 13.0, 100.0),
            Weight::Regular,
            self.palette.primary,
            rect(14.0, 13.0, 100.0, 17.0),
        );
        self.hint(
            &allow_label,
            "Allow in the theme's own colour, or in the accent colour set in System Settings.",
        );
        look.addSubview(&allow_label);
        let accent = ACCENTS.iter().position(|a| *a == config.look.accent);
        look.addSubview(&self.segmented(
            &["Theme", "Accent"],
            accent.unwrap_or(0),
            sel!(pickAccent:),
            rect(column - 14.0 - 140.0, 9.0, 140.0, 24.0),
        ));
        content.addSubview(&look);

        let opens = self.card(rect(right, y - 84.0, column, 84.0));
        let open_on = OPEN_ON.iter().position(|o| *o == config.notch.open_on);
        opens.addSubview(&self.segmented(
            &["Hover", "Click", "Shortcut"],
            open_on.unwrap_or(0),
            sel!(pickOpenOn:),
            rect(14.0, 46.0, column - 28.0, 26.0),
        ));
        let shortcut = crate::hotkey::display(&config.shortcuts.open);
        let reach = if shortcut.is_empty() {
            "No shortcut set in config.json".to_string()
        } else {
            format!("{shortcut} opens it from anywhere")
        };
        opens.addSubview(&self.label(
            &reach,
            12.0,
            Weight::Regular,
            self.palette.secondary,
            rect(14.0, 14.0, column - 28.0, 16.0),
        ));
        content.addSubview(&opens);
        y -= 84.0;

        let rows: Vec<ControlRow> = vec![
            (
                "Battery while kept awake",
                "On battery, once each per discharge",
                self.alert_picker(AlertPicker::Battery),
                "An arrival as the battery passes each one you pick, only while Peal keeps the Mac awake.",
            ),
            (
                "A closed lid sleeps again at",
                "So a dead battery isn't the price",
                self.alert_picker(AlertPicker::LidSleepsAt),
                "With the lid closed and kept awake on battery, below this the Mac sleeps after all.",
            ),
        ];
        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Keep awake", rect(left + 4.0, y, width, 14.0)));
        y -= 8.0;
        let group = self.control_group(rows, width);
        y -= group.frame().size.height;
        group.setFrameOrigin(CGPoint::new(left, y));
        content.addSubview(&group);

        y -= 14.0;
        (content, CANVAS_HEIGHT - y + 14.0)
    }

    /// Alerts: one row per kind of event (how it shows, how long, its
    /// sound, whether it comes through quiet hours), quiet hours, and other
    /// screens. Each cell offers a few values; config.json takes any.
    fn alerts_view(&self) -> (Retained<NSView>, CGFloat) {
        let p = self.palette;
        let content = self.blank_canvas();
        let left = EAR + 16.0;
        let width = PANEL_WIDTH - 32.0;
        let mut y = CANVAS_HEIGHT - self.height - 8.0 - 28.0;
        self.settings_header(&content, left, width, y);

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Each event", rect(left + 4.0, y, width, 14.0)));
        y -= 8.0;
        let table = self.rules_table(width);
        y -= table.frame().size.height;
        table.setFrameOrigin(CGPoint::new(left, y));
        content.addSubview(&table);

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Quiet hours", rect(left + 4.0, y, width, 14.0)));
        y -= 8.0 + 46.0;
        let quiet = self.card(rect(left, y, width, 46.0));
        let switch_x = width - 14.0 - 38.0;
        quiet.addSubview(&self.switch(
            Switch::QuietHours,
            "Quiet hours",
            rect(switch_x, 12.0, 38.0, 22.0),
        ));
        let hours = &self.config.quiet_hours;
        let to_x = switch_x - 20.0 - 74.0;
        let to = self.small_popup(
            &quiet_times(&hours.to),
            &hours.to,
            sel!(pickQuietTo:),
            0,
            rect(to_x, 12.0, 74.0, 22.0),
        );
        self.name(&to, "Quiet hours end");
        quiet.addSubview(&to);
        quiet.addSubview(&self.label(
            "to",
            11.0,
            Weight::Regular,
            p.secondary,
            rect(to_x - 22.0, 16.0, 18.0, 14.0),
        ));
        let from_x = to_x - 26.0 - 74.0;
        let from = self.small_popup(
            &quiet_times(&hours.from),
            &hours.from,
            sel!(pickQuietFrom:),
            0,
            rect(from_x, 12.0, 74.0, 22.0),
        );
        self.name(&from, "Quiet hours start");
        quiet.addSubview(&from);
        let text_width = from_x - 14.0 - 10.0;
        let title = self.label(
            "Quiet hours",
            13.0,
            Weight::Regular,
            p.primary,
            rect(14.0, 23.0, text_width, 17.0),
        );
        self.hint(
            &title,
            "Every day between these times, only the events ticked under the moon drop down or sound. The rest still show in the panel and the wings.",
        );
        quiet.addSubview(&title);
        quiet.addSubview(&self.label(
            "Only ticked events drop down or sound",
            11.0,
            Weight::Regular,
            p.secondary,
            rect(14.0, 8.0, text_width, 14.0),
        ));
        content.addSubview(&quiet);

        let no_notch = NO_NOTCH
            .iter()
            .position(|n| *n == self.config.notch.no_notch);
        let screens = self.segmented(
            &["Pill", "Banners", "Nothing"],
            no_notch.unwrap_or(0),
            sel!(pickNoNotch:),
            rect(0.0, 0.0, 0.0, 24.0),
        );
        screens.sizeToFit();
        let rows: Vec<ControlRow> = vec![
            (
                "Screens without a notch",
                "A second display, or a Mac without one",
                Retained::into_super(Retained::into_super(screens)),
                "A pill at the top of each such screen, a banner in Notification Center, or nothing there at all.",
            ),
            (
                "The pill stays",
                "As long as on the notch, or its own length",
                self.alert_picker(AlertPicker::PillSeconds),
                "How long the pill stays on a screen without a notch. Same follows each event's own length.",
            ),
            (
                "Follow Focus modes",
                "Arrivals become banners, which Focus can silence",
                Retained::into_super(Retained::into_super(self.switch(
                    Switch::FollowFocus,
                    "Follow Focus modes",
                    rect(0.0, 0.0, 38.0, 22.0),
                ))),
                "Peal can't read Focus itself, so it hands arrivals to Notification Center, which follows it.",
            ),
        ];
        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Other screens", rect(left + 4.0, y, width, 14.0)));
        y -= 8.0;
        let group = self.control_group(rows, width);
        y -= group.frame().size.height;
        group.setFrameOrigin(CGPoint::new(left, y));
        content.addSubview(&group);

        y -= 8.0 + 14.0;
        content.addSubview(&self.label(
            "Every cell is in config.json under rules, and takes any length or sound name.",
            11.0,
            Weight::Regular,
            p.secondary,
            rect(left + 4.0, y, width - 8.0, 14.0),
        ));
        y -= 12.0;
        (content, CANVAS_HEIGHT - y + 14.0)
    }

    /// The Alerts table: a row per event, with its colour, how it shows, how
    /// long it stays, its sound, and a tick for quiet hours.
    fn rules_table(&self, width: CGFloat) -> Retained<NSView> {
        let p = self.palette;
        let (head, row_h) = (24.0, 30.0);
        let height = head + 4.0 + row_h * RuleEvent::ALL.len() as CGFloat;
        let group = self.card(rect(0.0, 0.0, width, height));
        let (show_x, secs_x, sound_x, tick_x) = (144.0, 330.0, 396.0, width - 14.0 - 20.0);
        let head_y = height - head + 4.0;
        for (title, x, w) in [
            ("Event", 14.0, 110.0),
            ("Shows as", show_x, 180.0),
            ("Stays", secs_x, 64.0),
            ("Sound", sound_x, 104.0),
        ] {
            group.addSubview(&self.label(
                title,
                10.5,
                Weight::Semibold,
                p.secondary,
                rect(x + 2.0, head_y, w, 13.0),
            ));
        }
        if let Some(moon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("moon.fill"),
            Some(ns_string!("Comes through quiet hours")),
        ) {
            let view = NSImageView::initWithFrame(
                NSImageView::alloc(self.mtm),
                rect(tick_x + 3.0, head_y, 13.0, 13.0),
            );
            view.setImage(Some(&moon));
            view.setContentTintColor(Some(&ns_color(p.secondary)));
            self.hint(&view, "Ticked: comes through quiet hours.");
            group.addSubview(&view);
        }
        let target: &AnyObject = &self.actions;
        for (i, event) in RuleEvent::ALL.into_iter().enumerate() {
            let row_y = height - head - 2.0 - (i + 1) as CGFloat * row_h;
            if i > 0 {
                group.addSubview(&self.box_view(
                    rect(14.0, row_y + row_h, width - 14.0, 1.0),
                    p.border,
                    0.0,
                ));
            }
            let (name, hint) = rule_name(event);
            let dot = match event {
                RuleEvent::Approval | RuleEvent::CommandFailed => p.waiting,
                RuleEvent::Question | RuleEvent::Peal => QUESTION,
                RuleEvent::Waiting => p.waiting_text,
                RuleEvent::Finished | RuleEvent::CommandPassed => p.working,
                RuleEvent::Helper | RuleEvent::Track | RuleEvent::Notify => p.done,
            };
            group.addSubview(&self.box_view(rect(14.0, row_y + 11.0, 8.0, 8.0), dot, 4.0));
            let room = show_x - 28.0 - 4.0;
            let label = self.label(
                name,
                self.fitting(name, 12.5, room),
                Weight::Regular,
                p.primary,
                rect(28.0, row_y + 7.0, room, 16.0),
            );
            self.hint(&label, hint);
            group.addSubview(&label);

            let rules = &self.config.rules;
            let show = rules.show(event);
            let shows = rule_shows(event);
            let labels: Vec<_> = shows.iter().map(|(_, l)| NSString::from_str(l)).collect();
            let segments = unsafe {
                NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                    &NSArray::from_retained_slice(&labels),
                    NSSegmentSwitchTracking::SelectOne,
                    Some(target),
                    Some(sel!(pickRuleShow:)),
                    self.mtm,
                )
            };
            segments.setControlSize(NSControlSize::Small);
            segments.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            segments.sizeToFit();
            let seg_size = segments.frame().size;
            segments.setFrame(rect(
                show_x,
                row_y + (row_h - seg_size.height) / 2.0,
                seg_size.width.min(180.0),
                seg_size.height,
            ));
            segments.setSelectedSegment(
                shows
                    .iter()
                    .position(|(s, _)| *s == show)
                    .map_or(-1, |i| i as isize),
            );
            segments.setTag(i as isize);
            self.tone_segments(&segments);
            self.name(&segments, &format!("{name}: shows as"));
            group.addSubview(&segments);

            if event != RuleEvent::Helper {
                let answers = self.config.answers(event);
                let seconds = shown_seconds(&self.config, event);
                let titles: Vec<String> = rule_seconds(&self.config, event)
                    .iter()
                    .map(|s| format!("{s} s"))
                    .collect();
                let popup = self.small_popup(
                    &titles,
                    &format!("{seconds} s"),
                    sel!(pickRuleSeconds:),
                    i,
                    rect(secs_x, row_y + 4.0, 60.0, 22.0),
                );
                popup.setEnabled(show == Show::DropDown);
                self.name(&popup, &format!("{name}: stays"));
                self.hint(
                    &popup,
                    if answers {
                        "How long it stays down with its buttons. Hovering holds it. After that it waits in the panel and in its session."
                    } else {
                        "How long it stays down from the notch. Hovering holds it."
                    },
                );
                group.addSubview(&popup);
            }

            let current = rules.sound_name(event);
            let sounds: Vec<String> = sound_choices().map(String::from).collect();
            let chosen = if sounds.contains(&current) {
                current
            } else {
                match rules.sound(event) {
                    crate::banner::Sound::Named(name) => name.to_string(),
                    _ => config::NO_SOUND.to_string(),
                }
            };
            let popup = self.small_popup(
                &sounds,
                &chosen,
                sel!(pickSound:),
                i,
                rect(sound_x, row_y + 4.0, 100.0, 22.0),
            );
            popup.setEnabled(show != Show::Quiet);
            self.name(&popup, &format!("{name}: sound"));
            self.hint(&popup, "Picking one plays it.");
            group.addSubview(&popup);

            let tick = unsafe {
                NSButton::checkboxWithTitle_target_action(
                    ns_string!(""),
                    Some(target),
                    Some(sel!(toggleThrough:)),
                    self.mtm,
                )
            };
            tick.setFrame(rect(tick_x, row_y + 5.0, 20.0, 20.0));
            tick.setState(if rules.through_quiet_hours(event) {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            tick.setTag(i as isize);
            self.name(&tick, &format!("{name}: comes through quiet hours"));
            self.hint(
                &tick,
                "Ticked, it drops down and sounds during quiet hours too.",
            );
            group.addSubview(&tick);
        }
        group
    }

    /// A small popup of `titles` with `selected` picked, its tag saying
    /// which row it belongs to.
    fn small_popup(
        &self,
        titles: &[String],
        selected: &str,
        action: Sel,
        tag: usize,
        frame: CGRect,
    ) -> Retained<NSPopUpButton> {
        let popup =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(self.mtm), frame, false);
        let titles: Vec<_> = titles.iter().map(|t| NSString::from_str(t)).collect();
        popup.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
        popup.selectItemWithTitle(&NSString::from_str(selected));
        popup.setControlSize(NSControlSize::Small);
        popup.setFont(Some(&NSFont::systemFontOfSize(11.5)));
        popup.setTag(tag as isize);
        self.target(&popup, action);
        popup
    }

    /// One of the Alerts pickers, sized to its choices, its tag saying which.
    fn alert_picker(&self, picker: AlertPicker) -> Retained<NSView> {
        let choices = picker.choices(&self.config);
        let current = picker.current(&self.config);
        let labels: Vec<String> = choices.iter().map(|v| picker.label(*v)).collect();
        let labels: Vec<_> = labels.iter().map(|l| NSString::from_str(l)).collect();
        let target: &AnyObject = &self.actions;
        let control = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &NSArray::from_retained_slice(&labels),
                if picker.multi() {
                    NSSegmentSwitchTracking::SelectAny
                } else {
                    NSSegmentSwitchTracking::SelectOne
                },
                Some(target),
                Some(sel!(pickAlert:)),
                self.mtm,
            )
        };
        for (i, choice) in choices.iter().enumerate() {
            control.setSelected_forSegment(current.contains(choice), i as isize);
        }
        let tag = AlertPicker::ALL
            .iter()
            .position(|p| *p == picker)
            .unwrap_or(0);
        control.setTag(tag as isize);
        control.sizeToFit();
        self.tone_segments(&control);
        Retained::into_super(Retained::into_super(control))
    }

    /// Rows of a title, a quiet line and a control on the right, in one
    /// group, each row explained on hover.
    fn control_group(&self, rows: Vec<ControlRow>, width: CGFloat) -> Retained<NSView> {
        let p = self.palette;
        let row_height = 46.0;
        let height = row_height * rows.len() as CGFloat;
        let group = self.card(rect(0.0, 0.0, width, height));
        for (i, (title, detail, control, hint)) in rows.into_iter().enumerate() {
            let row_y = height - (i + 1) as CGFloat * row_height;
            if i > 0 {
                group.addSubview(&self.box_view(
                    rect(14.0, row_y + row_height, width - 14.0, 1.0),
                    p.border,
                    0.0,
                ));
            }
            let size = control.frame().size;
            control.setFrameOrigin(CGPoint::new(
                width - 14.0 - size.width,
                row_y + (row_height - size.height) / 2.0,
            ));
            let text_width = width - 14.0 - size.width - 36.0;
            let label = self.label(
                title,
                13.0,
                Weight::Regular,
                p.primary,
                rect(14.0, row_y + 23.0, text_width, 17.0),
            );
            self.hint(&label, hint);
            group.addSubview(&label);
            group.addSubview(&self.label(
                detail,
                11.0,
                Weight::Regular,
                p.secondary,
                rect(14.0, row_y + 8.0, text_width, 14.0),
            ));
            self.hint(&control, hint);
            group.addSubview(&control);
        }
        group
    }

    /// Claude: how the notch answers, and when it speaks up about usage.
    fn claude_view(&self) -> (Retained<NSView>, CGFloat) {
        let content = self.blank_canvas();
        let left = EAR + 16.0;
        let width = PANEL_WIDTH - 32.0;
        let mut y = CANVAS_HEIGHT - self.height - 8.0 - 28.0;
        self.settings_header(&content, left, width, y);
        let switch = |switch: Switch, name: &str| -> Retained<NSView> {
            Retained::into_super(Retained::into_super(self.switch(
                switch,
                name,
                rect(0.0, 0.0, 38.0, 22.0),
            )))
        };
        let groups: [(&str, Vec<ControlRow>); 2] = [
            (
                "Answering",
                vec![
                    (
                        "Allow and Deny here",
                        "The session's own prompt stays up too",
                        switch(Switch::ApproveFromNotch, "Allow and Deny here"),
                        "Requests can be answered from the notch. Whichever answer comes first, here or in the session, wins.",
                    ),
                    (
                        "Quiet when it's in front",
                        "Its app is already the front app",
                        switch(Switch::QuietWhenInFront, "Quiet when it's in front"),
                        "No drop-down or sound for a session whose app you're already in. The window itself would need Screen Recording.",
                    ),
                ],
            ),
            (
                "Usage left",
                vec![
                    (
                        "Near the session limit",
                        "Of the five-hour window, once each",
                        self.alert_picker(AlertPicker::Session),
                        "An arrival as the session passes each one you pick. None picked, none at all.",
                    ),
                    (
                        "Near the week limit",
                        "Once each per week",
                        self.alert_picker(AlertPicker::Week),
                        "An arrival as the week passes each one you pick. None picked, none at all.",
                    ),
                    (
                        "Running out early",
                        "When the week's pace ends it before it resets",
                        switch(Switch::PaceWarning, "Running out early"),
                        "From half the week used, when it would run out 12 hours or more before the reset. Both numbers are in config.json.",
                    ),
                    (
                        "Sign-in ended",
                        "Claude Code needs claude auth login again",
                        switch(Switch::SignInWarning, "Sign-in ended"),
                        "Once, when Anthropic refuses Claude Code's sign-in or it stays expired while a session works. Usage and New session wait until you sign in again.",
                    ),
                    (
                        "Rings turn clay at",
                        "The context ring and the session ring",
                        self.alert_picker(AlertPicker::ClayAt),
                        "The context ring in a row's model chip, and the session ring by the cup.",
                    ),
                ],
            ),
        ];
        for (title, rows) in groups {
            y -= 18.0 + 14.0;
            content.addSubview(&self.section(title, rect(left + 4.0, y, width, 14.0)));
            y -= 8.0;
            let group = self.control_group(rows, width);
            y -= group.frame().size.height;
            group.setFrameOrigin(CGPoint::new(left, y));
            content.addSubview(&group);
        }
        y -= 14.0;
        (content, CANVAS_HEIGHT - y + 14.0)
    }

    /// About: the version and its update, the shortcuts, the settings file
    /// and Quit.
    fn about_view(&self) -> (Retained<NSView>, CGFloat) {
        let p = self.palette;
        let content = self.blank_canvas();
        let left = EAR + 16.0;
        let width = PANEL_WIDTH - 32.0;
        let column = (width - 10.0) / 2.0;
        let right = left + column + 10.0;
        let mut y = CANVAS_HEIGHT - self.height - 8.0 - 28.0;
        self.settings_header(&content, left, width, y);

        y -= 14.0 + 64.0;
        let about = self.card(rect(left, y, width, 64.0));
        let icon =
            NSImageView::initWithFrame(NSImageView::alloc(self.mtm), rect(14.0, 12.0, 40.0, 40.0));
        icon.setImage(
            NSApplication::sharedApplication(self.mtm)
                .applicationIconImage()
                .as_deref(),
        );
        about.addSubview(&icon);
        let current = env!("CARGO_PKG_VERSION");
        about.addSubview(&self.label(
            &format!("Peal {current}"),
            13.5,
            Weight::Semibold,
            p.primary,
            rect(64.0, 34.0, 240.0, 18.0),
        ));
        let checked = crate::update::last_checked().map(|at| {
            let ago = at.elapsed().unwrap_or_default();
            match panel_view::age(ago).as_str() {
                "just now" => "checked just now".to_string(),
                age => format!("checked {age} ago"),
            }
        });
        let line = match (&self.update, &self.update_failed, self.checking) {
            (Some((version, true)), ..) => format!("Installing {version}…"),
            (Some((version, false)), Some(reason), _) => {
                format!("Couldn't install {version}: {reason}")
            }
            (Some((version, false)), None, _) => match &checked {
                Some(checked) => format!("{version} is out · {checked}"),
                None => format!("{version} is out"),
            },
            (None, _, true) => "Checking…".to_string(),
            (None, ..) => match &checked {
                Some(checked) => format!("Up to date · {checked}"),
                None => "Checks once a day".to_string(),
            },
        };
        about.addSubview(&self.label(
            &line,
            12.0,
            Weight::Regular,
            p.secondary,
            rect(64.0, 14.0, width - 64.0 - 230.0, 16.0),
        ));
        let font = self.font(12.5, Weight::Semibold);
        let mut x = width - 14.0;
        let mut buttons: Vec<(&str, Sel, bool, &str)> = Vec::new();
        match &self.update {
            Some((_, installing)) => {
                buttons.push((
                    "Update",
                    sel!(update:),
                    !installing,
                    "Download it, swap it in and restart Peal. Settings stay.",
                ));
                buttons.push((
                    "What's new",
                    sel!(releaseNotes:),
                    true,
                    "The release notes, on GitHub.",
                ));
            }
            None => buttons.push((
                "Check now",
                sel!(checkUpdate:),
                !self.checking,
                "Look for a newer Peal now, not tomorrow.",
            )),
        }
        for (i, (title, action, enabled, hint)) in buttons.into_iter().enumerate() {
            let w = text_width(title, &font) + 24.0;
            x -= w;
            let primary = i == 0 && action == sel!(update:);
            let button = self.pill_button(
                title,
                action,
                Some(if primary { p.allow } else { p.raised.into() }),
                if primary { p.allow_text } else { p.primary },
                rect(x, 18.0, w, 28.0),
            );
            button.setFont(Some(&font));
            button.setEnabled(enabled);
            self.hint(&button, hint);
            about.addSubview(&button);
            x -= 6.0;
        }
        content.addSubview(&about);

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Shortcuts", rect(left + 4.0, y, column, 14.0)));
        content.addSubview(&self.section("Peal", rect(right + 4.0, y, column, 14.0)));
        y -= 8.0;
        let row_height = 46.0;
        let shortcuts = [
            ("Open Peal", &self.config.shortcuts.open),
            ("New session", &self.config.shortcuts.new_session),
            ("Wake me when done", &self.config.shortcuts.wake),
        ];
        let keys_height = row_height * shortcuts.len() as CGFloat;
        let keys = self.card(rect(left, y - keys_height, column, keys_height));
        let key_font = self.font(11.5, Weight::Semibold);
        for (i, (name, combo)) in shortcuts.into_iter().enumerate() {
            let row_y = keys_height - (i + 1) as CGFloat * row_height;
            if i > 0 {
                keys.addSubview(&self.box_view(
                    rect(14.0, row_y + row_height, column - 14.0, 1.0),
                    p.border,
                    0.0,
                ));
            }
            keys.addSubview(&self.label(
                name,
                13.0,
                Weight::Regular,
                p.primary,
                rect(14.0, row_y + 14.0, column - 120.0, 17.0),
            ));
            let shown = crate::hotkey::display(combo);
            let shown = if shown.is_empty() {
                "Off".to_string()
            } else {
                shown
            };
            let w = text_width(&shown, &key_font) + 14.0;
            let cap = self.box_view(
                rect(column - 14.0 - w, row_y + 12.0, w, 22.0),
                p.raised,
                6.0,
            );
            let label = self.label(
                &shown,
                11.5,
                Weight::Semibold,
                p.primary,
                rect(0.0, 3.0, w, 15.0),
            );
            label.setAlignment(NSTextAlignment::Center);
            cap.addSubview(&label);
            keys.addSubview(&cap);
        }
        self.hint(
            &keys,
            "Change them under \"shortcuts\" in the settings file.",
        );
        content.addSubview(&keys);

        let peal_height = row_height * 3.0;
        let peal = self.card(rect(right, y - peal_height, column, peal_height));
        for (i, (title, detail, button, action)) in [
            (
                "Settings file",
                "~/.config/peal/config.json",
                "Reveal",
                sel!(revealConfig:),
            ),
            (
                "Log",
                "~/Library/Logs/Peal/peal.log",
                "Reveal",
                sel!(revealLog:),
            ),
            ("Quit Peal", "Back at your next login", "Quit", sel!(quit:)),
        ]
        .into_iter()
        .enumerate()
        {
            let row_y = peal_height - (i + 1) as CGFloat * row_height;
            if i > 0 {
                peal.addSubview(&self.box_view(
                    rect(14.0, row_y + row_height, column - 14.0, 1.0),
                    p.border,
                    0.0,
                ));
            }
            peal.addSubview(&self.label(
                title,
                13.0,
                Weight::Regular,
                p.primary,
                rect(14.0, row_y + 23.0, column - 110.0, 17.0),
            ));
            peal.addSubview(&self.label(
                detail,
                11.0,
                Weight::Regular,
                p.secondary,
                rect(14.0, row_y + 8.0, column - 110.0, 14.0),
            ));
            let w = text_width(button, &font) + 24.0;
            let control = self.pill_button(
                button,
                action,
                Some(p.raised.into()),
                p.primary,
                rect(column - 14.0 - w, row_y + 9.0, w, 28.0),
            );
            control.setFont(Some(&font));
            peal.addSubview(&control);
        }
        content.addSubview(&peal);
        y -= keys_height.max(peal_height) + 14.0;
        (content, CANVAS_HEIGHT - y + 14.0)
    }

    fn section(&self, title: &str, frame: CGRect) -> Retained<NSTextField> {
        self.label(
            title,
            HEADING_SIZE,
            Weight::Semibold,
            self.palette.done,
            frame,
        )
    }

    /// Rows of title, detail and a switch in one rounded box.
    fn switch_group(&self, rows: &[(Switch, &str, &str)], width: CGFloat) -> Retained<NSView> {
        let row_height = 46.0;
        let height = row_height * rows.len() as CGFloat;
        let group = self.card(rect(0.0, 0.0, width, height));
        let text_width = width - 14.0 - 38.0 - 22.0;
        for (i, (switch, title, detail)) in rows.iter().enumerate() {
            let row_y = height - (i + 1) as CGFloat * row_height;
            if i > 0 {
                group.addSubview(&self.box_view(
                    rect(14.0, row_y + row_height, width - 14.0, 1.0),
                    self.palette.border,
                    0.0,
                ));
            }
            group.addSubview(&self.label(
                title,
                13.0,
                Weight::Regular,
                self.palette.primary,
                rect(14.0, row_y + 23.0, text_width, 17.0),
            ));
            group.addSubview(&self.label(
                detail,
                11.0,
                Weight::Regular,
                self.palette.secondary,
                rect(14.0, row_y + 8.0, text_width, 14.0),
            ));
            group.addSubview(&self.switch(
                *switch,
                title,
                rect(width - 14.0 - 38.0, row_y + 12.0, 38.0, 22.0),
            ));
        }
        group
    }

    /// At the right end of `frame`: how wide a switch is depends on macOS.
    fn switch(&self, switch: Switch, name: &str, frame: CGRect) -> Retained<NSSwitch> {
        let control = NSSwitch::initWithFrame(NSSwitch::alloc(self.mtm), frame);
        control.setControlSize(NSControlSize::Small);
        let size: CGSize = unsafe { msg_send![&*control, fittingSize] };
        control.setFrame(rect(
            frame.origin.x + frame.size.width - size.width,
            frame.origin.y + (frame.size.height - size.height) / 2.0,
            size.width,
            size.height,
        ));
        self.name(&control, name);
        control.setState(if switch.get(&self.config) {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        let index = Switch::ALL.iter().position(|s| *s == switch).unwrap_or(0);
        control.setTag(index as isize);
        self.target(&control, sel!(toggle:));
        control
    }

    fn segmented(
        &self,
        labels: &[&str],
        selected: usize,
        action: Sel,
        frame: CGRect,
    ) -> Retained<NSSegmentedControl> {
        let labels: Vec<_> = labels.iter().map(|l| NSString::from_str(l)).collect();
        let target: &AnyObject = &self.actions;
        let control = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &NSArray::from_retained_slice(&labels),
                NSSegmentSwitchTracking::SelectOne,
                Some(target),
                Some(action),
                self.mtm,
            )
        };
        control.setFrame(frame);
        control.setSelectedSegment(selected as isize);
        self.tone_segments(&control);
        control
    }

    /// The picked segment in the panel's grey, unless the theme's Allow is the
    /// system accent too.
    fn tone_segments(&self, control: &NSSegmentedControl) {
        if let Paint::Fill(_) = self.palette.allow {
            control.setSelectedSegmentBezelColor(Some(&ns_color(0x5A5A5E)));
        }
    }

    /// Glass needs macOS 26; before that it says so, and draws as Hardware.
    fn theme_popup(&self, frame: CGRect) -> Retained<NSPopUpButton> {
        let popup =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(self.mtm), frame, false);
        let titles: Vec<_> = Theme::ALL
            .iter()
            .map(|t| match t {
                Theme::Glass if !has_glass() => format!("{} (macOS 26)", theme::name(*t)),
                _ => theme::name(*t).to_string(),
            })
            .map(|t| NSString::from_str(&t))
            .collect();
        popup.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
        let current = Theme::ALL
            .iter()
            .position(|t| *t == self.config.look.theme)
            .unwrap_or(0);
        popup.selectItemAtIndex(current as isize);
        popup.setControlSize(NSControlSize::Small);
        popup.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        self.target(&popup, sel!(pickTheme:));
        popup
    }

    fn target(&self, control: &NSControl, action: Sel) {
        let target: &AnyObject = &self.actions;
        unsafe {
            control.setTarget(Some(target));
            control.setAction(Some(action));
        }
    }

    fn blank_canvas(&self) -> Retained<NSView> {
        NSView::initWithFrame(
            NSView::alloc(self.mtm),
            rect(0.0, 0.0, CANVAS_WIDTH, CANVAS_HEIGHT),
        )
    }

    fn box_view(&self, frame: CGRect, color: impl Into<Fill>, radius: CGFloat) -> Retained<NSView> {
        let view = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
        self.fill_view(&view, color.into(), radius);
        view
    }

    /// A box of its own on the panel: a drawer, a player, a group of settings.
    fn card(&self, frame: CGRect) -> Retained<NSView> {
        let p = self.palette;
        let card = self.box_view(frame, p.row, p.row_radius);
        if let Some(layer) = card.layer() {
            layer.setBorderWidth(1.0);
            layer.setBorderColor(Some(&cg(p.border)));
        }
        card
    }

    /// A row's box. With a session, clicking it opens that session, and one
    /// that lies flat lights up under the pointer.
    fn row_box(
        &self,
        frame: CGRect,
        session: Option<&str>,
        fills: RowFills,
        radius: CGFloat,
    ) -> Retained<NSView> {
        let Some(session) = session else {
            return self.box_view(frame, fills.rest, radius);
        };
        let view = PealRowView::alloc(self.mtm).set_ivars(fills);
        let view: Retained<PealRowView> = unsafe { msg_send![super(view), initWithFrame: frame] };
        let _: () = unsafe { msg_send![&*view, setIdentifier: &*NSString::from_str(session)] };
        self.fill_view(&view, fills.rest, radius);
        view.addTrackingArea(&hover_area(&view));
        Retained::into_super(view)
    }

    fn fill_view(&self, view: &NSView, fill: Fill, radius: CGFloat) {
        let layer = CALayer::new();
        layer.setBackgroundColor(Some(&cg(fill)));
        layer.setCornerRadius(radius);
        layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
        view.setLayer(Some(&layer));
        view.setWantsLayer(true);
    }

    /// Art and glyphs keep a hairline edge, so a dark one doesn't vanish
    /// into the black.
    fn image_view(
        &self,
        image: Option<&NSImage>,
        frame: CGRect,
        radius: CGFloat,
    ) -> Retained<NSImageView> {
        let view = NSImageView::initWithFrame(NSImageView::alloc(self.mtm), frame);
        view.setImage(image);
        view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(radius);
            layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
            layer.setMasksToBounds(true);
            layer.setBackgroundColor(Some(&rgb(ART_PLACEHOLDER)));
            layer.setBorderWidth(0.5);
            layer.setBorderColor(Some(&cg(HAIRLINE)));
        }
        view
    }

    /// The system font, or its monospaced cut in a theme that asks for it.
    fn font(&self, size: CGFloat, weight: Weight) -> Retained<NSFont> {
        let weight = unsafe {
            match weight {
                Weight::Regular => NSFontWeightRegular,
                Weight::Semibold => NSFontWeightSemibold,
                Weight::Bold => NSFontWeightBold,
            }
        };
        if self.palette.mono {
            NSFont::monospacedSystemFontOfSize_weight(size, weight)
        } else {
            NSFont::systemFontOfSize_weight(size, weight)
        }
    }

    fn label(
        &self,
        text: &str,
        size: CGFloat,
        weight: Weight,
        color: u32,
        frame: CGRect,
    ) -> Retained<NSTextField> {
        let label = NSTextField::labelWithString(&NSString::from_str(text), self.mtm);
        label.setFont(Some(&self.font(size, weight)));
        label.setTextColor(Some(&ns_color(color)));
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        label.setFrame(frame);
        label
    }

    fn new_button(&self, title: &str, action: Sel, frame: CGRect) -> Retained<PealButton> {
        let button = button(self.mtm, &self.actions, action, frame);
        button.setTitle(&NSString::from_str(title));
        button
    }

    /// A borderless button, filled or bare: Allow, Deny, Done. Fully
    /// rounded unless the theme squares its buttons off.
    fn pill_button(
        &self,
        title: &str,
        action: Sel,
        background: Option<Paint>,
        tint: u32,
        frame: CGRect,
    ) -> Retained<PealButton> {
        let button = self.new_button(title, action, frame);
        button.setBordered(false);
        button.setFont(Some(&self.font(13.0, Weight::Semibold)));
        button.setContentTintColor(Some(&ns_color(tint)));
        button.setWantsLayer(true);
        if let Some(layer) = button.layer() {
            let color = background.map(|paint| match paint {
                Paint::Fill(fill) => cg(fill),
                Paint::SystemAccent => accent_color(),
            });
            layer.setBackgroundColor(color.as_deref());
            layer.setCornerRadius(
                self.palette
                    .button_radius
                    .unwrap_or(frame.size.height / 2.0),
            );
        }
        button
    }

    /// Runs down to the hold's deadline in the render server: one animation,
    /// no per-second updates.
    fn countdown_ring(&self, fraction: f64, seconds: f64, frame: CGRect) -> Retained<NSView> {
        self.ring(fraction, seconds, self.palette.waiting, frame)
    }

    /// A ring drawn to `fraction` from the top, clockwise, over a faint
    /// track of the same colour; with `seconds`, it runs down to empty in
    /// the render server.
    fn ring(&self, fraction: f64, seconds: f64, color: u32, frame: CGRect) -> Retained<NSView> {
        let view = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
        let root = CALayer::new();
        view.setLayer(Some(&root));
        view.setWantsLayer(true);
        let size = frame.size.width;
        let path = CGMutablePath::new();
        let half = size / 2.0;
        // From the top, clockwise; bottom-up coordinates, so the top is π/2.
        unsafe {
            CGMutablePath::add_arc(
                Some(&path),
                std::ptr::null(),
                half,
                half,
                half - 0.75,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::FRAC_PI_2 - std::f64::consts::TAU,
                true,
            )
        };
        let track = Fill {
            rgb: color,
            alpha: 0.25,
        };
        for (color, end, runs) in [(track, 1.0, false), (Fill::from(color), fraction, true)] {
            let arc = CAShapeLayer::new();
            arc.setFrame(rect(0.0, 0.0, size, size));
            arc.setPath(Some(&path));
            arc.setFillColor(None);
            arc.setStrokeColor(Some(&cg(color)));
            arc.setLineWidth(1.5);
            arc.setLineCap(unsafe { kCALineCapRound });
            arc.setStrokeEnd(end);
            if runs && seconds > 0.0 {
                let run_down =
                    CABasicAnimation::animationWithKeyPath(Some(ns_string!("strokeEnd")));
                unsafe {
                    run_down.setFromValue(Some(NSNumber::new_f64(end).as_ref()));
                    run_down.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
                }
                run_down.setDuration(seconds);
                arc.setStrokeEnd(0.0);
                arc.addAnimation_forKey(&run_down, Some(ns_string!("countdown")));
            }
            root.addSublayer(&arc);
        }
        view
    }

    /// A short bar filled to `fraction` over a faint track of its colour.
    fn bar(&self, fraction: f64, color: u32, frame: CGRect) -> Retained<NSView> {
        let radius = frame.size.height / 2.0;
        let track = self.box_view(
            frame,
            Fill {
                rgb: color,
                alpha: 0.25,
            },
            radius,
        );
        let filled = frame.size.width * fraction.clamp(0.0, 1.0);
        if filled > 0.0 {
            track.addSubview(&self.box_view(
                rect(0.0, 0.0, filled.max(frame.size.height), frame.size.height),
                color,
                radius,
            ));
        }
        track
    }

    /// The ring's colour and the hand's. The ring turns clay near the
    /// session's limit; the hand runs from white to the theme's used-up
    /// colour as the week is used. Old numbers are grey.
    fn dial_colors(&self, usage: &UsageView) -> (u32, u32) {
        let p = self.palette;
        if usage.stale {
            return (p.done, p.done);
        }
        let ring = if usage.session_over {
            p.done
        } else if usage.session >= self.config.warnings.clay() {
            p.waiting
        } else {
            p.primary
        };
        (ring, mix(p.primary, p.used_up, usage.week))
    }

    /// The usage dial: the ring is the five-hour session, filling clockwise
    /// from the top; the hand is the week, from twelve at its reset to a full
    /// turn when it's used up.
    fn dial(
        &self,
        usage: &UsageView,
        line: CGFloat,
        hand: CGFloat,
        marks: bool,
        frame: CGRect,
    ) -> Retained<NSView> {
        let p = self.palette;
        let (ring, hand_color) = self.dial_colors(usage);
        let view = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
        let root = CALayer::new();
        view.setLayer(Some(&root));
        view.setWantsLayer(true);
        let size = frame.size.width;
        let half = size / 2.0;
        let radius = half - line / 2.0;
        let stroke = |path: &CGMutablePath, color: Fill, width: CGFloat, end: f64| {
            let shape = CAShapeLayer::new();
            shape.setFrame(rect(0.0, 0.0, size, size));
            shape.setPath(Some(path));
            shape.setFillColor(None);
            shape.setStrokeColor(Some(&cg(color)));
            shape.setLineWidth(width);
            shape.setLineCap(unsafe { kCALineCapRound });
            shape.setStrokeEnd(end);
            root.addSublayer(&shape);
        };
        let none = std::ptr::null();
        let circle = CGMutablePath::new();
        // From the top, clockwise; bottom-up coordinates, so the top is π/2.
        unsafe {
            CGMutablePath::add_arc(
                Some(&circle),
                none,
                half,
                half,
                radius,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::FRAC_PI_2 - std::f64::consts::TAU,
                true,
            )
        };
        stroke(
            &circle,
            Fill {
                rgb: p.primary,
                alpha: 0.16,
            },
            line,
            1.0,
        );
        if usage.session > 0.0 {
            stroke(&circle, Fill::from(ring), line, usage.session);
        }
        if marks {
            let ticks = CGMutablePath::new();
            let (outer, inner) = (radius - line / 2.0 - 3.0, radius - line / 2.0 - 8.0);
            for quarter in 0..4 {
                let angle = quarter as f64 * std::f64::consts::FRAC_PI_2;
                let (sin, cos) = angle.sin_cos();
                unsafe {
                    CGMutablePath::move_to_point(
                        Some(&ticks),
                        none,
                        half + outer * sin,
                        half + outer * cos,
                    );
                    CGMutablePath::add_line_to_point(
                        Some(&ticks),
                        none,
                        half + inner * sin,
                        half + inner * cos,
                    );
                }
            }
            stroke(&ticks, Fill::from(p.done), 2.0, 1.0);
        }
        let angle = std::f64::consts::TAU * usage.week;
        let length = radius - line / 2.0 - if marks { 10.0 } else { 1.5 };
        let needle = CGMutablePath::new();
        unsafe {
            CGMutablePath::move_to_point(Some(&needle), none, half, half);
            CGMutablePath::add_line_to_point(
                Some(&needle),
                none,
                half + length * angle.sin(),
                half + length * angle.cos(),
            );
        }
        stroke(&needle, Fill::from(hand_color), hand, 1.0);
        view
    }

    /// The gauge's strip under the tabs: the dial large, then the session
    /// and the week, each used and when it resets, and how old it all is.
    fn usage_strip(
        &self,
        content: &NSView,
        usage: &UsageView,
        left: CGFloat,
        width: CGFloat,
        y: CGFloat,
    ) -> CGFloat {
        const HEIGHT: CGFloat =
            12.0 + 13.0 + 6.0 + 22.0 + 6.0 + 6.0 + 6.0 + 15.0 + 10.0 + 14.0 + 12.0;
        let p = self.palette;
        let top = y - 4.0;
        let strip = self.card(rect(left, top - HEIGHT, width, HEIGHT));
        let (ring, hand) = self.dial_colors(usage);
        let grey = |color: u32| if usage.stale { p.done } else { color };
        let column_w = (width - 24.0 - 16.0) / 2.0;
        let columns = [
            (
                "This session",
                &usage.session_pct,
                usage.session,
                &usage.session_reset,
                ring,
                if usage.session >= self.config.warnings.clay() && !usage.session_over {
                    p.waiting_text
                } else {
                    grey(p.primary)
                },
                "The five-hour session: the ring on the dial.",
            ),
            (
                "The week",
                &usage.week_pct,
                usage.week,
                &usage.week_reset,
                hand,
                hand,
                "The week: the hand on the dial.",
            ),
        ];
        let small = self.font(11.5, Weight::Regular);
        for (i, (heading, pct, share, reset, color, text, hint)) in columns.into_iter().enumerate()
        {
            // "· in 3 days" goes first when the line is too long: the day
            // already says when.
            let reset = match reset.split_once(" · in ") {
                Some((when, _)) if text_width(reset, &small) > column_w + 4.0 => when,
                _ => reset.as_str(),
            };
            let x = 12.0 + i as CGFloat * (column_w + 16.0);
            let mut y = HEIGHT - 12.0 - 13.0;
            let label = self.heading(heading, rect(x - 2.0, y, column_w, 13.0));
            self.hint(&label, hint);
            strip.addSubview(&label);
            y -= 6.0 + 22.0;
            strip.addSubview(&self.label(
                pct,
                18.0,
                Weight::Semibold,
                text,
                rect(x - 2.0, y, column_w, 22.0),
            ));
            y -= 6.0 + 6.0;
            strip.addSubview(&self.bar(share, color, rect(x, y, column_w, 6.0)));
            y -= 6.0 + 15.0;
            strip.addSubview(&self.label(
                reset,
                11.5,
                Weight::Regular,
                p.secondary,
                rect(x - 2.0, y, column_w + 4.0, 15.0),
            ));
        }
        strip.addSubview(&self.label(
            &usage.freshness,
            11.0,
            Weight::Regular,
            p.done,
            rect(10.0, 12.0, width - 20.0, 14.0),
        ));
        content.addSubview(&strip);
        top - HEIGHT - 10.0
    }

    /// An opened row: Now, Tasks, Helpers and Guard, two to a line, each a
    /// heading over a few lines.
    fn expansion(&self, view: &NSView, row: &RowView, frame: CGRect) {
        let p = self.palette;
        let cells = expansion_cells(row);
        let column_w = (frame.size.width - 16.0) / 2.0;
        let bold = self.font(11.5, Weight::Semibold);
        let mut top = frame.origin.y + frame.size.height - 2.0;
        for pair in cells.chunks(2) {
            for (i, (heading, lines)) in pair.iter().enumerate() {
                let x = frame.origin.x + i as CGFloat * (column_w + 16.0);
                view.addSubview(&self.heading(heading, rect(x - 2.0, top - 14.0, column_w, 14.0)));
                for (j, line) in lines.iter().enumerate() {
                    let y = top - 13.0 - 4.0 - (j + 1) as CGFloat * CELL_LINE;
                    let text = |text: &str, color: u32, x: CGFloat, w: CGFloat, weight: Weight| {
                        view.addSubview(&self.label(
                            text,
                            11.5,
                            weight,
                            color,
                            rect(x - 2.0, y, w + 4.0, 15.0),
                        ));
                    };
                    match line {
                        CellLine::Trail(step) => {
                            let (color, age_color) = match step.state {
                                StepState::Running => (p.working, p.done),
                                StepState::Done => (p.done, p.done),
                                StepState::Failed | StepState::Denied => (p.removed, p.removed),
                            };
                            let dot = rect(x + 1.0, y + 5.0, DOT, DOT);
                            // The rail that joins a call to the one before it.
                            if matches!(lines.get(j + 1), Some(CellLine::Trail(_))) {
                                view.addSubview(&self.box_view(
                                    rect(
                                        x + 1.0 + (DOT - 1.0) / 2.0,
                                        y + 5.0 - (CELL_LINE - DOT) + 1.0,
                                        1.0,
                                        CELL_LINE - DOT - 2.0,
                                    ),
                                    p.chip,
                                    0.0,
                                ));
                            }
                            let mark = self.box_view(dot, color, DOT / 2.0);
                            if step.state == StepState::Running
                                && let Some(layer) = mark.layer()
                            {
                                layer.addSublayer(&halo(p.working));
                            }
                            view.addSubview(&mark);
                            let age_w = text_width(&step.age, &self.font(11.5, Weight::Regular));
                            let end = x + column_w - age_w;
                            text(
                                &step.age,
                                age_color,
                                end - 2.0,
                                age_w + 2.0,
                                Weight::Regular,
                            );
                            let tool_x = x + 16.0;
                            let tool_w = (text_width(&step.tool, &bold) + 2.0).min(column_w / 2.0);
                            text(&step.tool, p.primary, tool_x, tool_w, Weight::Semibold);
                            let arg_x = tool_x + tool_w + 4.0;
                            text(
                                &step.argument,
                                p.secondary,
                                arg_x,
                                (end - 8.0 - arg_x).max(0.0),
                                Weight::Regular,
                            );
                        }
                        CellLine::Step(state, step) => {
                            let dot = rect(x, y + 2.5, 10.0, 10.0);
                            match state {
                                TodoState::Done => {
                                    view.addSubview(&self.box_view(dot, p.working, 5.0))
                                }
                                TodoState::Doing => {
                                    view.addSubview(&self.ring(0.75, 0.0, p.working, dot))
                                }
                                TodoState::Pending => {
                                    view.addSubview(&self.ring(0.0, 0.0, p.done, dot))
                                }
                            }
                            let color = if *state == TodoState::Doing {
                                p.primary
                            } else {
                                p.secondary
                            };
                            text(step, color, x + 16.0, column_w - 16.0, Weight::Regular);
                        }
                        CellLine::Pair(first, rest) => {
                            let first_w = (text_width(first, &bold) + 2.0).min(column_w / 2.0);
                            text(first, p.primary, x, first_w, Weight::Semibold);
                            let rest_x = x + first_w + 6.0;
                            text(
                                rest,
                                p.secondary,
                                rest_x,
                                x + column_w - rest_x,
                                Weight::Regular,
                            );
                        }
                        CellLine::Quiet(note) => text(note, p.done, x, column_w, Weight::Regular),
                    }
                }
            }
            let lines = pair.iter().map(|(_, lines)| lines.len()).max().unwrap_or(0);
            top -= 13.0 + 4.0 + lines as CGFloat * CELL_LINE + 12.0;
        }
    }

    fn symbol_button(
        &self,
        symbol: &str,
        description: &str,
        action: Sel,
        tint: u32,
        frame: CGRect,
    ) -> Retained<PealButton> {
        let button = self.new_button("", action, frame);
        button.setBordered(false);
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(symbol),
            Some(&NSString::from_str(description)),
        );
        button.setImage(image.as_deref());
        button.setContentTintColor(Some(&ns_color(tint)));
        self.name(&button, description);
        button
    }
}

impl Drop for Notch {
    fn drop(&mut self) {
        // A display change replaces the notch; one that had the keyboard
        // mustn't leave the next one able to take it on any click.
        KEYABLE.set(false);
        self.panel.orderOut(None);
    }
}

/// A push button, as `buttonWithTitle:target:action:` makes one but without
/// its size-to-fit, which on macOS 26 measures a SwiftUI view: about a
/// millisecond a button, for a frame every caller sets anyway.
fn button(
    mtm: MainThreadMarker,
    target: &AnyObject,
    action: Sel,
    frame: CGRect,
) -> Retained<PealButton> {
    let button: Retained<PealButton> =
        unsafe { msg_send![PealButton::alloc(mtm), initWithFrame: frame] };
    unsafe {
        button.setTarget(Some(target));
        button.setAction(Some(action));
    }
    button.addTrackingArea(&hover_area(&button));
    button
}

/// Gives a button that has no fill corners, so the pointer lights it up.
fn rounded(button: &PealButton, radius: CGFloat) {
    button.setWantsLayer(true);
    if let Some(layer) = button.layer() {
        layer.setCornerRadius(radius);
    }
}

/// Fades a new row in as it drops into place; with Reduce Motion, the fade
/// alone.
fn slide_in(view: &NSView) {
    let Some(layer) = view.layer() else {
        return;
    };
    let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
    unsafe {
        fade.setFromValue(Some(NSNumber::new_f64(0.0).as_ref()));
        fade.setToValue(Some(NSNumber::new_f64(1.0).as_ref()));
    }
    fade.setDuration(0.25);
    layer.addAnimation_forKey(&fade, Some(ns_string!("arrive-fade")));
    if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
        return;
    }
    let drop = CASpringAnimation::animationWithKeyPath(Some(ns_string!("transform.translation.y")));
    drop.setMass(1.0);
    drop.setStiffness(STIFFNESS);
    drop.setDamping(DAMPING);
    drop.setDuration(drop.settlingDuration());
    // Bottom-up coordinates: it starts above its place and drops down.
    unsafe {
        drop.setFromValue(Some(NSNumber::new_f64(14.0).as_ref()));
        drop.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
    }
    layer.addAnimation_forKey(&drop, Some(ns_string!("arrive-drop")));
}

/// A row of a panel that has just opened: it fades in and settles down
/// into place, `delay` after the panel starts to grow.
fn rise(view: &NSView, delay: f64) {
    let Some(layer) = view.layer() else {
        return;
    };
    layer.addAnimation_forKey(&fade(0.0, 1.0, delay, 0.24), Some(ns_string!("rise-fade")));
    if reduce_motion() {
        return;
    }
    let settle =
        CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.translation.y")));
    unsafe {
        // Bottom-up coordinates: it starts a little above its place.
        settle.setFromValue(Some(NSNumber::new_f64(6.0).as_ref()));
        settle.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
        settle.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            kCAMediaTimingFunctionEaseOut,
        )));
        settle.setBeginTime(CACurrentMediaTime() + delay);
        settle.setFillMode(kCAFillModeBackwards);
    }
    settle.setDuration(0.32);
    layer.addAnimation_forKey(&settle, Some(ns_string!("rise")));
}

/// Whether `peal install-shell` has added its lines to `~/.zshrc`.
/// `peal install-shell` writes the script and `uninstall-shell` deletes it.
/// The script, not `.zshrc`: Peal can't see a `ZDOTDIR` set in the shell.
fn shell_hooked() -> bool {
    std::env::var_os("HOME")
        .is_some_and(|home| PathBuf::from(home).join(".config/peal/shell.zsh").exists())
}

/// What the notch takes from a drag: files and folders, files promised by
/// apps that have none yet (Mail, Photos), and pictures that are only data.
fn droppable() -> Retained<NSArray<NSString>> {
    let mut types: Vec<Retained<NSString>> = unsafe {
        vec![
            NSPasteboardTypeFileURL.copy(),
            NSPasteboardTypePNG.copy(),
            NSPasteboardTypeTIFF.copy(),
        ]
    };
    types.extend(NSFilePromiseReceiver::readableDraggedTypes().to_vec());
    NSArray::from_retained_slice(&types)
}

fn from_shelf(info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
    info.draggingSource()
        .is_some_and(|source| unsafe { msg_send![&*source, isKindOfClass: ShelfItem::class()] })
}

/// Files are held where they are. A promised file is written into a folder
/// of Peal's own and arrives as a drop of its own once it's there; a
/// picture that is only data is saved there as a PNG.
fn take_drop(pasteboard: &NSPasteboard) -> Vec<(PathBuf, bool)> {
    let files_only = NSNumber::new_bool(true);
    let options = NSDictionary::from_slices(
        &[unsafe { NSPasteboardURLReadingFileURLsOnlyKey }],
        &[&*files_only as &AnyObject],
    );
    let urls = unsafe {
        pasteboard
            .readObjectsForClasses_options(&NSArray::from_slice(&[NSURL::class()]), Some(&options))
    };
    let files: Vec<(PathBuf, bool)> = urls
        .map(|urls| urls.to_vec())
        .unwrap_or_default()
        .iter()
        .filter_map(|url| url.downcast_ref::<NSURL>()?.path())
        .map(|path| (PathBuf::from(path.to_string()), false))
        .collect();
    if !files.is_empty() {
        return files;
    }
    let promises = unsafe {
        pasteboard.readObjectsForClasses_options(
            &NSArray::from_slice(&[NSFilePromiseReceiver::class()]),
            None,
        )
    }
    .map(|promises| promises.to_vec())
    .unwrap_or_default();
    let mut promised = false;
    for promise in promises
        .iter()
        .filter_map(|p| p.downcast_ref::<NSFilePromiseReceiver>())
    {
        let Some(dir) = shelf::kept_dir() else {
            continue;
        };
        let dir = NSURL::fileURLWithPath(&NSString::from_str(&dir.to_string_lossy()));
        let arrived = RcBlock::new(
            |url: std::ptr::NonNull<NSURL>, error: *mut objc2_foundation::NSError| {
                if !error.is_null() {
                    return;
                }
                // SAFETY: AppKit hands over a live URL for the length of the call.
                if let Some(path) = unsafe { url.as_ref() }.path() {
                    crate::notch_event(Event::Dropped(vec![(
                        PathBuf::from(path.to_string()),
                        true,
                    )]));
                }
            },
        );
        PROMISES.with(|queue| unsafe {
            promise.receivePromisedFilesAtDestination_options_operationQueue_reader(
                &dir,
                &NSDictionary::new(),
                queue,
                &arrived,
            );
        });
        promised = true;
    }
    if promised {
        return Vec::new();
    }
    let png = pasteboard
        .dataForType(unsafe { NSPasteboardTypePNG })
        .or_else(|| {
            let tiff = pasteboard.dataForType(unsafe { NSPasteboardTypeTIFF })?;
            let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
            unsafe {
                rep.representationUsingType_properties(
                    NSBitmapImageFileType::PNG,
                    &NSDictionary::new(),
                )
            }
        });
    let saved = png.and_then(|png| {
        let path = shelf::kept_dir()?.join("Image.png");
        std::fs::write(&path, png.to_vec()).ok()?;
        Some(path)
    });
    saved.map(|path| vec![(path, true)]).unwrap_or_default()
}

/// The item's ID, what can be done with it, and its path.
fn shelf_item(view: &ShelfItem) -> Option<(u64, String, PathBuf)> {
    let mark: Option<Retained<NSString>> = unsafe { msg_send![view, identifier] };
    let mark = mark?.to_string();
    let mut parts = mark.splitn(3, '\u{1f}');
    let id = parts.next()?.parse().ok()?;
    let flags = parts.next()?.to_string();
    Some((id, flags, PathBuf::from(parts.next()?)))
}

/// Starts dragging the item out, as a file, with its picture under the
/// cursor.
fn drag_out(view: &ShelfItem, event: &NSEvent) {
    let Some((_, _, path)) = shelf_item(view) else {
        return;
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let item = NSDraggingItem::initWithPasteboardWriter(
        NSDraggingItem::alloc(),
        ProtocolObject::<dyn NSPasteboardWriting>::from_ref(&*url),
    );
    let picture = view
        .subviews()
        .iter()
        .find_map(|sub| sub.downcast::<NSImageView>().ok()?.image());
    let bounds = view.bounds();
    unsafe {
        item.setDraggingFrame_contents(bounds, picture.as_deref().map(|image| image as &AnyObject));
    }
    DRAGGING_OUT.set(true);
    view.beginDraggingSessionWithItems_event_source(
        &NSArray::from_retained_slice(&[item]),
        event,
        ProtocolObject::from_ref(view),
    );
}

fn show_on_hover(view: &ShelfItem, on: bool) {
    for sub in view.subviews().iter() {
        let id: Option<Retained<NSString>> = unsafe { msg_send![&*sub, identifier] };
        if id.is_some_and(|id| id.to_string() == "hover") {
            sub.setHidden(!on);
        }
    }
}

fn shelf_menu(view: &ShelfItem) -> Option<Retained<NSMenu>> {
    let (_, flags, _) = shelf_item(view)?;
    let mtm = MainThreadMarker::from(view);
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let pin = if flags.contains('p') {
        "Unpin"
    } else {
        "Pin to the shelf"
    };
    for (title, action, enabled) in [
        (Some(pin), sel!(pinItem:), flags.contains('t')),
        (Some("Copy"), sel!(copyItem:), true),
        (Some("Copy path"), sel!(copyPath:), true),
        (Some("Show in Finder"), sel!(revealItem:), true),
        (None, sel!(removeItem:), true),
        (Some("Remove"), sel!(removeItem:), true),
    ] {
        let Some(title) = title else {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            continue;
        };
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(action),
                ns_string!(""),
            )
        };
        unsafe { item.setTarget(Some(view)) };
        item.setEnabled(enabled);
        menu.addItem(&item);
    }
    Some(menu)
}

/// As Finder copies a file: pasted in a chat box, it's attached; in a text
/// field, its path. A picture carries itself too, for what only takes
/// images.
fn copy_file(path: &Path) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let item = NSPasteboardItem::new();
    if let Some(link) = url.absoluteString() {
        item.setString_forType(&link, unsafe { NSPasteboardTypeFileURL });
    }
    item.setString_forType(&NSString::from_str(&path.to_string_lossy()), unsafe {
        NSPasteboardTypeString
    });
    if shelf::is_picture(path) {
        let png = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
        if png && let Ok(bytes) = std::fs::read(path) {
            item.setData_forType(&NSData::with_bytes(&bytes), unsafe { NSPasteboardTypePNG });
        } else if let Some(tiff) = NSImage::initWithContentsOfFile(
            NSImage::alloc(),
            &NSString::from_str(&path.to_string_lossy()),
        )
        .and_then(|image| image.TIFFRepresentation())
        {
            item.setData_forType(&tiff, unsafe { NSPasteboardTypeTIFF });
        }
    }
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    pasteboard.writeObjects(&NSArray::from_retained_slice(&[
        ProtocolObject::from_retained(item),
    ]));
}

/// `14m`, `2h`, `1h 42m`.
fn short_length(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

const TOO_LONG: &str = "too long to show, allow in the session";

/// The parts there are, dots between them, as one sentence.
fn join(parts: &[&str]) -> String {
    let parts: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    let text = parts.join(" · ");
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

/// A row without its countdown, which runs by itself.
fn still(row: &RowView) -> RowView {
    let mut row = row.clone();
    if let Some(approval) = &mut row.approval {
        approval.fraction = 0.0;
        approval.seconds = 0.0;
    }
    row
}

/// A request as it dropped down: what a redraw would have to change.
#[derive(Clone, PartialEq)]
struct Asked {
    key: String,
    /// Which question of several.
    step: usize,
    row: RowView,
    /// How many wait behind it.
    more: usize,
}

/// The parts of the panel that need new views when they change; the progress
/// and elapsed time move on their own.
fn structure(view: &PanelView) -> PanelView {
    let mut view = view.clone();
    view.rows = view.rows.iter().map(still).collect();
    // Other tabs show no rows, but for how many the wake drawer can pick.
    if view.tab != Tab::Sessions && view.drawer != Some(Drawer::Wake) {
        view.rows.clear();
        view.alike = None;
        (view.more_working, view.more_finished) = (0, 0);
    }
    if let Some(music) = &mut view.music {
        music.elapsed.clear();
        music.fraction = 0.0;
        music.remaining = None;
    }
    view
}

/// Whether two rows differ only in what their head shows, which leaves
/// their height and everything around them as it was.
fn same_shape(old: &RowView, new: &RowView) -> bool {
    let mut head_swapped = new.clone();
    head_swapped.status.clone_from(&old.status);
    head_swapped.tone = old.tone;
    head_swapped.title.clone_from(&old.title);
    head_swapped.model.clone_from(&old.model);
    head_swapped.context.clone_from(&old.context);
    head_swapped.mid_turn = old.mid_turn;
    head_swapped.wake = old.wake;
    // The quiet line's words change in place; whether there is one changes
    // the row's height.
    if old.quiet.is_empty() == new.quiet.is_empty() {
        head_swapped.quiet.clone_from(&old.quiet);
    }
    if !old.expanded && !new.expanded {
        head_swapped.trail.clone_from(&old.trail);
        head_swapped.plan.clone_from(&old.plan);
        head_swapped.helpers.clone_from(&old.helpers);
        head_swapped.guarded.clone_from(&old.guarded);
        head_swapped.guarded_total = old.guarded_total;
    }
    head_swapped == *old
}

/// Above the menu bar on every Space, full-screen ones included, and never
/// hidden for want of being the active app.
pub fn overlay(panel: &NSPanel) {
    unsafe { panel.setReleasedWhenClosed(false) };
    // Panels hide whenever their app isn't active, and Peal never is.
    panel.setHidesOnDeactivate(false);
    panel.setLevel(NSMainMenuWindowLevel + 3);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            // Without this, macOS 13+ keeps the panel off another app's
            // full-screen Space, the case the notch matters most in.
            | NSWindowCollectionBehavior::CanJoinAllApplications
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
}

/// What an arrival shows beside its text: album art, or the source's glyph.
pub fn picture(banner: &Banner, glyphs: &Glyphs) -> Option<Retained<NSImage>> {
    match &banner.image {
        Some(Image::File(path)) => image(path),
        Some(Image::Glyph(Glyph::Claude)) => glyphs.claude.clone(),
        Some(Image::Glyph(Glyph::Peal)) => glyphs.peal.clone(),
        Some(Image::Glyph(Glyph::Default)) | None => glyphs.default.clone(),
    }
}

/// The arrival glyphs, read once from the bundle.
pub struct Glyphs {
    pub claude: Option<Retained<NSImage>>,
    pub default: Option<Retained<NSImage>>,
    pub peal: Option<Retained<NSImage>>,
}

impl Glyphs {
    pub fn load(resources: Option<&Path>) -> Self {
        let glyph = |name: &str| resources.and_then(|dir| image(&dir.join("Glyphs").join(name)));
        Self {
            claude: glyph("claude.png"),
            default: glyph("default.png"),
            peal: glyph("peal.png"),
        }
    }
}

/// VoiceOver says an arrival once, as the pill or notch shows it; what
/// needs you interrupts whatever it was reading.
pub fn speak(banner: &Banner) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let line = banner.line();
    let text = match (banner.urgent(), line.is_empty()) {
        (true, true) => format!("{} needs you", banner.title),
        (true, false) => format!("{} needs you: {line}", banner.title),
        (false, true) => banner.title.clone(),
        (false, false) => format!("{}. {line}", banner.title),
    };
    let priority = if banner.urgent() {
        NSAccessibilityPriorityLevel::High
    } else {
        NSAccessibilityPriorityLevel::Medium
    };
    let text = NSString::from_str(&text);
    let priority = NSNumber::new_isize(priority.0);
    unsafe {
        let info = NSDictionary::<NSString, AnyObject>::from_slices(
            &[NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey],
            &[text.as_ref(), priority.as_ref()],
        );
        NSAccessibilityPostNotificationWithUserInfo(
            &NSApplication::sharedApplication(mtm),
            NSAccessibilityAnnouncementRequestedNotification,
            Some(&info),
        );
    }
}

pub fn play(sound: Sound) {
    let name = match sound {
        Sound::Named(name) => name,
        Sound::Default => "Tink",
        Sound::Silent => return,
    };
    if let Some(sound) = NSSound::soundNamed(&NSString::from_str(name)) {
        sound.play();
    }
}

/// Places, choices and Done are capsules in every theme; actions take the
/// theme's corner.
fn round(button: &NSView) {
    if let Some(layer) = button.layer() {
        layer.setCornerRadius(button.frame().size.height / 2.0);
    }
}

fn symbol_exists(name: &str) -> bool {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
        .is_some()
}

/// A question's option buttons, and the line under them.
const OPTION_HEIGHT: CGFloat = 30.0;
const OPTION_GAP: CGFloat = 4.0;
const QUESTION_FOOT: CGFloat = 28.0;

/// A line in an opened row's grid.
enum CellLine<'a> {
    Trail(&'a Step),
    Step(TodoState, &'a str),
    /// Something bold, then what it's on: a helper, or a Guard lane.
    Pair(&'a str, &'a str),
    Quiet(String),
}

/// The most lines a cell of the opened grid lists; past them, a count.
const CELL_LINES: usize = 4;
const CELL_LINE: CGFloat = 16.0;
/// The plan steps an opened row lists; past them, the window follows the
/// step being done.
const PLAN_LINES: usize = 5;

/// An opened row's cells, in order: Now always, then Tasks, Helpers and
/// Guard when it has them.
fn expansion_cells(row: &RowView) -> Vec<(String, Vec<CellLine<'_>>)> {
    let mut cells = Vec::new();
    let mut now: Vec<CellLine> = row
        .trail
        .iter()
        .take(CELL_LINES)
        .map(CellLine::Trail)
        .collect();
    if now.is_empty() {
        now.push(CellLine::Quiet("Nothing yet".into()));
    }
    cells.push(("Now".to_string(), now));
    if let Some(plan) = &row.plan {
        cells.push((
            format!("Tasks · {}", plan.progress),
            plan_window(&plan.steps)
                .iter()
                .map(|(step, state)| CellLine::Step(*state, step))
                .collect(),
        ));
    }
    let counted = |lines: &mut Vec<CellLine>, total: usize| {
        if total > CELL_LINES {
            lines.push(CellLine::Quiet(format!("+{} more", total - CELL_LINES)));
        }
    };
    if !row.helpers.is_empty() {
        let mut lines: Vec<CellLine> = row
            .helpers
            .iter()
            .take(CELL_LINES)
            .map(|(kind, call, _)| CellLine::Pair(kind, call))
            .collect();
        counted(&mut lines, row.helpers.len());
        cells.push((format!("Helpers · {}", row.helpers.len()), lines));
    }
    if !row.guarded.is_empty() {
        let total = row.guarded_total;
        let mut lines: Vec<CellLine> = row
            .guarded
            .iter()
            .take(CELL_LINES)
            .map(|(lane, calls)| CellLine::Pair(lane, calls))
            .collect();
        counted(&mut lines, row.guarded.len());
        cells.push((format!("Guard allowed {total}"), lines));
    }
    cells
}

/// Only what needs you is a card; the rest lies flat until the pointer is
/// on it, so the list reads as one and the requests stand out.
fn is_card(row: &RowView) -> bool {
    row.group == Group::NeedsYou
}

fn row_pad(row: &RowView) -> CGFloat {
    if is_card(row) { CARD_PAD } else { FLAT_PAD }
}

/// The space between a row and the next.
fn row_gap(row: &RowView) -> CGFloat {
    if is_card(row) { CARD_GAP } else { FLAT_GAP }
}

/// The quiet third line shows unless the list is busy.
fn shows_quiet(row: &RowView) -> bool {
    !row.short && !row.quiet.is_empty()
}

fn head_height(row: &RowView) -> CGFloat {
    row_pad(row) * 2.0 + ROW_LINES + if shows_quiet(row) { QUIET_LINE } else { 0.0 }
}

/// A dispatched session's buttons, when it isn't waiting on you.
fn run_bar_height(row: &RowView) -> CGFloat {
    if row.run.is_some() && row.approval.is_none() {
        RUN_BAR
    } else {
        0.0
    }
}

fn expansion_height(row: &RowView) -> CGFloat {
    if !row.expanded {
        return 0.0;
    }
    2.0 + expansion_cells(row)
        .chunks(2)
        .map(|pair| {
            let lines = pair.iter().map(|(_, lines)| lines.len()).max().unwrap_or(0);
            13.0 + 4.0 + lines as CGFloat * CELL_LINE + 12.0
        })
        .sum::<CGFloat>()
}

/// The steps of a plan worth showing: all of them, or a window that keeps
/// the one being done in view.
fn plan_window(steps: &[(String, TodoState)]) -> &[(String, TodoState)] {
    if steps.len() <= PLAN_LINES {
        return steps;
    }
    let doing = steps
        .iter()
        .position(|(_, state)| *state != TodoState::Done)
        .unwrap_or(steps.len() - 1);
    let start = doing.saturating_sub(1).min(steps.len() - PLAN_LINES);
    &steps[start..start + PLAN_LINES]
}

/// The context ring in the model chip.
const CONTEXT_RING: CGFloat = 9.0;

/// What the New session tab has picked and typed.
struct Compose {
    projects: Vec<String>,
    project: usize,
    mode: usize,
    /// Run on a branch of its own, in a worktree.
    separate: bool,
    prompt: Option<Retained<NSTextField>>,
    /// Why the last start failed.
    error: Option<String>,
    /// A start is under way: adding a worktree can take a while.
    starting: bool,
}

impl Default for Compose {
    fn default() -> Self {
        Self {
            projects: Vec::new(),
            project: 0,
            mode: 0,
            separate: true,
            prompt: None,
            error: None,
            starting: false,
        }
    }
}

/// Scrolling commands, keyed by row and request.
type Scrolled = Vec<(String, Retained<NSScrollView>)>;

/// A row's request, as the panel keeps things that outlive a rebuild.
fn request_key(id: &str, request: Option<u64>) -> String {
    format!("{id}#{request:?}")
}

/// How far through a request of questions you are, and what you picked
/// for each.
#[derive(Debug, Clone, Default, PartialEq)]
struct Answering {
    step: usize,
    picked: Vec<Vec<usize>>,
}
/// Row views as drawn, each with its frame.
type Drawn = Vec<(Retained<NSView>, CGRect)>;

/// A row's command or question, laid out.
struct Detail {
    view: Retained<NSView>,
    height: CGFloat,
    /// One line with Deny and Allow beside it.
    inline: bool,
    /// Longer than the notch lays out: Allow isn't offered.
    too_long: bool,
    /// Set when it is taller than its box and scrolls.
    scroll: Option<Retained<NSScrollView>>,
}

fn home_relative(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(home.trim_end_matches('/')) {
        Some(rest) if !home.is_empty() && rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}

/// How far down a scrolling command has been read.
fn from_top(scroll: &NSScrollView) -> CGFloat {
    let Some(document) = scroll.documentView() else {
        return 0.0;
    };
    let clip = scroll.contentView().bounds();
    if document.isFlipped() {
        clip.origin.y
    } else {
        document.frame().size.height - clip.size.height - clip.origin.y
    }
}

pub fn rect(x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(width, height))
}

/// Starts from the shape's current position, so a spring interrupted halfway
/// carries on from where it is.
fn spring(key_path: &NSString, grow: bool) -> Retained<CASpringAnimation> {
    let (stiffness, damping) = if grow {
        (STIFFNESS, DAMPING)
    } else {
        (SHRINK_STIFFNESS, SHRINK_DAMPING)
    };
    let spring = CASpringAnimation::animationWithKeyPath(Some(key_path));
    spring.setMass(1.0);
    spring.setStiffness(stiffness);
    spring.setDamping(damping);
    spring.setDuration(spring.settlingDuration().min(SPRING_TIME));
    spring
}

fn fade(from: f32, to: f32, delay: f64, duration: f64) -> Retained<CABasicAnimation> {
    let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
    unsafe {
        fade.setFromValue(Some(NSNumber::new_f32(from).as_ref()));
        fade.setToValue(Some(NSNumber::new_f32(to).as_ref()));
        fade.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            kCAMediaTimingFunctionEaseOut,
        )));
        if delay > 0.0 {
            fade.setBeginTime(CACurrentMediaTime() + delay);
            fade.setFillMode(kCAFillModeBackwards);
        }
    }
    fade.setDuration(duration);
    fade
}

/// Fades a new screen in a beat after the shape starts moving, and springs it
/// up from `scale` about the notch. With Reduce Motion, the fade alone.
fn fade_in(view: &NSView, scale: CGFloat) {
    let Some(layer) = view.layer() else {
        return;
    };
    layer.addAnimation_forKey(
        &fade(0.0, 1.0, CONTENT_DELAY, CONTENT_IN),
        Some(ns_string!("fade")),
    );
    if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
        return;
    }
    // The view spans the canvas; scale about its top centre, the notch,
    // measured from wherever AppKit put the layer's anchor.
    let bounds = layer.bounds();
    let anchor = layer.anchorPoint();
    let x = CANVAS_WIDTH / 2.0 - anchor.x * bounds.size.width;
    let y = CANVAS_HEIGHT - anchor.y * bounds.size.height;
    let from = CATransform3D::new_translation(-x, -y, 0.0)
        .concat(CATransform3D::new_scale(scale, scale, 1.0))
        .concat(CATransform3D::new_translation(x, y, 0.0));
    let settle = spring(ns_string!("transform"), true);
    unsafe {
        settle.setFromValue(Some(NSValue::valueWithCATransform3D(from).as_ref()));
        settle.setToValue(Some(
            NSValue::valueWithCATransform3D(CATransform3D::new_scale(1.0, 1.0, 1.0)).as_ref(),
        ));
        settle.setBeginTime(CACurrentMediaTime() + CONTENT_DELAY);
        settle.setFillMode(kCAFillModeBackwards);
    }
    layer.addAnimation_forKey(&settle, Some(ns_string!("settle")));
}

/// Fades the old screen out, then removes it. It is already behind the new
/// one, which takes the clicks.
/// Fades from wherever it is on screen, so an interrupted fade turns back
/// rather than jumping.
fn crossfade(view: &NSView, to: f32, delay: f64, duration: f64) {
    let Some(layer) = view.layer() else {
        view.setAlphaValue(to.into());
        return;
    };
    let from = on_screen_opacity(&layer);
    view.setAlphaValue(to.into());
    layer.addAnimation_forKey(&fade(from, to, delay, duration), Some(ns_string!("fade")));
}

fn crossfade_layer(layer: &CALayer, to: f32, delay: f64, duration: f64) {
    let from = on_screen_opacity(layer);
    without_actions(|| layer.setOpacity(to));
    layer.addAnimation_forKey(&fade(from, to, delay, duration), Some(ns_string!("fade")));
}

fn fade_away(view: Retained<NSView>) {
    let Some(layer) = view.layer() else {
        view.removeFromSuperview();
        return;
    };
    CATransaction::begin();
    let leaving = view.clone();
    let done = RcBlock::new(move || leaving.removeFromSuperview());
    unsafe { CATransaction::setCompletionBlock(Some(&done)) };
    layer.addAnimation_forKey(&fade(1.0, 0.0, 0.0, CONTENT_OUT), Some(ns_string!("fade")));
    view.setAlphaValue(0.0);
    CATransaction::commit();
}

/// Holds a wing back until the shape has nearly reached it, then fades it up
/// to whatever opacity it was given, sliding `from` points sideways into
/// place.
fn appear(layer: &CALayer, delay: f64, from: f64) {
    let to = layer.opacity();
    if to <= 0.0 {
        return;
    }
    layer.addAnimation_forKey(
        &fade(0.0, to, delay, CONTENT_IN),
        Some(ns_string!("appear")),
    );
    if reduce_motion() {
        return;
    }
    let slide = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.translation.x")));
    unsafe {
        slide.setFromValue(Some(NSNumber::new_f64(from).as_ref()));
        slide.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
        slide.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            kCAMediaTimingFunctionEaseOut,
        )));
        slide.setBeginTime(CACurrentMediaTime() + delay);
        slide.setFillMode(kCAFillModeBackwards);
    }
    slide.setDuration(0.36);
    layer.addAnimation_forKey(&slide, Some(ns_string!("slide")));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// A hairline around art and glyphs, so a dark cover keeps its edge on the
/// black notch.
/// How long the cursor rests before a hint shows, and how wide it wraps.
/// Opening Settings looks for a release again once the last look is older.
const UPDATE_RECHECK: Duration = Duration::from_secs(60 * 60);
const HINT_DELAY: Duration = Duration::from_millis(600);
const HINT_WIDTH: CGFloat = 260.0;
const HINT_FILL: Fill = Fill {
    rgb: 0x2C2C2E,
    alpha: 0.98,
};

const HAIRLINE: Fill = Fill {
    rgb: 0xFFFFFF,
    alpha: 0.18,
};

fn status_layers(root: &CALayer, scale: CGFloat) -> StatusLayers {
    let round = |size: CGFloat| {
        let layer = CALayer::new();
        layer.setBounds(rect(0.0, 0.0, size, size));
        layer.setCornerRadius(size / 2.0);
        layer.setOpacity(0.0);
        layer
    };
    let halo = round(DOT);
    root.addSublayer(&halo);
    let dot = round(DOT);
    root.addSublayer(&dot);

    let ring = round(DOT);
    ring.setBorderWidth(1.5);
    let arc = arc_layer();
    ring.addSublayer(&arc);
    root.addSublayer(&ring);

    let check = CAShapeLayer::new();
    check.setBounds(rect(0.0, 0.0, CHECK, CHECK));
    let tick = CGMutablePath::new();
    unsafe {
        let none = std::ptr::null();
        CGMutablePath::move_to_point(Some(&tick), none, 1.35, 4.3);
        CGMutablePath::add_line_to_point(Some(&tick), none, 3.4, 2.2);
        CGMutablePath::add_line_to_point(Some(&tick), none, 7.65, 6.75);
    }
    check.setPath(Some(&tick));
    check.setFillColor(None);
    check.setLineWidth(1.4);
    check.setLineCap(unsafe { kCALineCapRound });
    check.setLineJoin(unsafe { kCALineJoinRound });
    check.setOpacity(0.0);
    root.addSublayer(&check);

    let text = || {
        let layer = CATextLayer::new();
        layer.setFontSize(LABEL_SIZE);
        layer.setContentsScale(scale);
        layer.setAlignmentMode(unsafe { kCAAlignmentLeft });
        layer.setOpacity(0.0);
        root.addSublayer(&layer);
        layer
    };
    StatusLayers {
        dot,
        halo,
        ring,
        arc,
        check,
        count: text(),
        second: text(),
        word: text(),
        held: text(),
    }
}

/// The ring around a mark that asks for you, or is the one running.
fn halo(color: u32) -> Retained<CALayer> {
    let halo = CALayer::new();
    let size = DOT + 2.0 * HALO;
    halo.setFrame(rect(-HALO, -HALO, size, size));
    halo.setCornerRadius(size / 2.0);
    halo.setBorderWidth(HALO);
    halo.setBorderColor(Some(&cg(Fill {
        rgb: color,
        alpha: 0.35,
    })));
    halo
}

/// Says when the pointer is over a view.
fn under_pointer(view: &NSView) -> bool {
    let Some(window) = view.window() else {
        return false;
    };
    let at = view.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
    let size = view.bounds().size;
    (0.0..size.width).contains(&at.x) && (0.0..size.height).contains(&at.y)
}

fn hover_area(view: &NSView) -> Retained<NSTrackingArea> {
    unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            NSTrackingArea::alloc(),
            CGRect::ZERO,
            NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect,
            Some(view),
            None,
        )
    }
}

/// The working ring's arc: a quarter of the circle, turned by `spin`.
fn arc_layer() -> Retained<CAShapeLayer> {
    let arc = CAShapeLayer::new();
    arc.setFrame(rect(0.0, 0.0, DOT, DOT));
    let path = CGMutablePath::new();
    let half = DOT / 2.0;
    // Clockwise from the top, in bottom-up coordinates.
    unsafe {
        CGMutablePath::add_arc(
            Some(&path),
            std::ptr::null(),
            half,
            half,
            half - 0.75,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2 - std::f64::consts::TAU,
            true,
        )
    };
    arc.setPath(Some(&path));
    arc.setFillColor(None);
    arc.setLineWidth(1.5);
    arc.setLineCap(unsafe { kCALineCapRound });
    arc.setStrokeEnd(0.25);
    arc
}

/// Drawn before a shell command, and no part of it.
const PROMPT: &str = "$ ";

/// The program a shell command runs, as a UTF-16 range of the detail
/// ("$ npm run build" → "npm").
fn program(detail: &str) -> Option<NSRange> {
    let command = detail.strip_prefix(PROMPT)?;
    let start = PROMPT.encode_utf16().count();
    let name = command.split_whitespace().next()?;
    let skipped = command.len() - command.trim_start().len();
    let offset = command[..skipped].encode_utf16().count();
    Some(NSRange::new(start + offset, name.encode_utf16().count()))
}

/// Waiting: a soft ring pulses out from the dot every couple of seconds.
fn pulse(halo: &CALayer) {
    if unsafe { halo.animationForKey(ns_string!("pulse")) }.is_some() {
        return;
    }
    let ease = CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionEaseOut });
    let grow = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.scale")));
    let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
    unsafe {
        grow.setFromValue(Some(NSNumber::new_f64(1.0).as_ref()));
        grow.setToValue(Some(NSNumber::new_f64(2.4).as_ref()));
        fade.setFromValue(Some(NSNumber::new_f64(0.55).as_ref()));
        fade.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
    }
    for (key, animation) in [("pulse", grow), ("pulse-fade", fade)] {
        animation.setDuration(1.8);
        animation.setRepeatCount(f32::INFINITY);
        animation.setTimingFunction(Some(&ease));
        halo.addAnimation_forKey(&animation, Some(&NSString::from_str(key)));
    }
}

/// Working: the arc turns once a second.
fn spin(ring: &CALayer) {
    if unsafe { ring.animationForKey(ns_string!("spin")) }.is_some() {
        return;
    }
    let turn = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.rotation.z")));
    unsafe {
        turn.setFromValue(Some(NSNumber::new_f64(0.0).as_ref()));
        // Negative is clockwise in bottom-up coordinates.
        turn.setToValue(Some(NSNumber::new_f64(-std::f64::consts::TAU).as_ref()));
    }
    turn.setDuration(1.0);
    turn.setRepeatCount(f32::INFINITY);
    ring.addAnimation_forKey(&turn, Some(ns_string!("spin")));
}

/// A subagent finished: a single ring grows out from around the glyph and
/// fades, staying inside the wing. With reduced motion it only fades.
fn ring_out(ripple: &CALayer, still: bool) {
    // Fading at an even pace while the ring eases out keeps it visible for
    // most of its growth; easing both had it gone almost at once.
    let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
    unsafe {
        fade.setFromValue(Some(NSNumber::new_f64(0.9).as_ref()));
        fade.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
    }
    fade.setDuration(0.9);
    ripple.addAnimation_forKey(&fade, Some(ns_string!("ripple-fade")));
    if still {
        return;
    }
    let grow = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.scale")));
    unsafe {
        grow.setFromValue(Some(NSNumber::new_f64(1.0).as_ref()));
        // 24 pt to 31 pt: the wing is 32 pt tall.
        grow.setToValue(Some(NSNumber::new_f64(1.3).as_ref()));
    }
    grow.setDuration(0.9);
    grow.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe {
        kCAMediaTimingFunctionEaseOut
    })));
    ripple.addAnimation_forKey(&grow, Some(ns_string!("ripple")));
}

/// Done: the check draws itself once, then sits still.
fn draw_on(check: &CAShapeLayer) {
    let draw = CABasicAnimation::animationWithKeyPath(Some(ns_string!("strokeEnd")));
    unsafe {
        draw.setFromValue(Some(NSNumber::new_f64(0.0).as_ref()));
        draw.setToValue(Some(NSNumber::new_f64(1.0).as_ref()));
        draw.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            kCAMediaTimingFunctionEaseOut,
        )));
        draw.setBeginTime(CACurrentMediaTime() + 0.15);
        draw.setFillMode(kCAFillModeBackwards);
    }
    draw.setDuration(0.35);
    check.addAnimation_forKey(&draw, Some(ns_string!("draw")));
}

/// The new number comes up from below when it grows, down from above when
/// it shrinks.
fn roll(layer: &CATextLayer, from: usize, to: usize) {
    if from == to {
        return;
    }
    let push = CATransition::animation();
    unsafe {
        push.setType(kCATransitionPush);
        push.setSubtype(Some(if to > from {
            kCATransitionFromBottom
        } else {
            kCATransitionFromTop
        }));
        push.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
            kCAMediaTimingFunctionEaseOut,
        )));
    }
    push.setDuration(0.3);
    layer.setMasksToBounds(true);
    layer.addAnimation_forKey(&push, Some(ns_string!("roll")));
}

fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Liquid Glass, from macOS 26.
pub fn has_glass() -> bool {
    objc2::runtime::AnyClass::get(c"NSGlassEffectView").is_some()
}

fn text_width(text: &str, font: &NSFont) -> CGFloat {
    let key: &NSString = unsafe { NSFontAttributeName };
    let value: &AnyObject = font.as_ref();
    let attributes = NSDictionary::from_slices(&[key], &[value]);
    let size = unsafe { NSString::from_str(text).sizeWithAttributes(Some(&attributes)) };
    size.width.ceil()
}

fn set_font(layer: &CATextLayer, font: &NSFont) {
    // NSFont is toll-free bridged to CTFont, which CATextLayer takes.
    unsafe { layer.setFont(Some(&*(font as *const NSFont as *const CFType))) };
    layer.setFontSize(font.pointSize());
}

pub fn cg(fill: Fill) -> CFRetained<CGColor> {
    let (r, g, b) = channels(fill.rgb);
    CGColor::new_srgb(r, g, b, fill.alpha)
}

/// The accent colour from System Settings, read at draw time.
fn accent_color() -> CFRetained<CGColor> {
    layer_color(&NSColor::controlAccentColor()).unwrap_or_else(|| rgb(0x0A84FF))
}

fn layer_color(color: &NSColor) -> Option<CFRetained<CGColor>> {
    let color: *mut CGColor = unsafe { msg_send![color, CGColor] };
    // SAFETY: NSColor returns a valid CGColor it owns; retaining it keeps it
    // alive past the NSColor.
    std::ptr::NonNull::new(color).map(|color| unsafe { CFRetained::retain(color) })
}

pub fn without_actions(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}

pub fn image(path: &Path) -> Option<Retained<NSImage>> {
    NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(path.to_str()?))
}

/// From `a` toward `b` by `t`, 0 to 1.
fn mix(a: u32, b: u32, t: f64) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let (from, to) = (((a >> shift) & 0xFF) as f64, ((b >> shift) & 0xFF) as f64);
        ((from + (to - from) * t).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

fn channels(hex: u32) -> (CGFloat, CGFloat, CGFloat) {
    let channel = |shift: u32| CGFloat::from((hex >> shift) & 0xFF) / 255.0;
    (channel(16), channel(8), channel(0))
}

pub fn rgb(hex: u32) -> CFRetained<CGColor> {
    let (r, g, b) = channels(hex);
    CGColor::new_srgb(r, g, b, 1.0)
}

fn ns_color(hex: u32) -> Retained<NSColor> {
    let (r, g, b) = channels(hex);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)
}

/// The path as drawn right now, mid-animation or not.
fn on_screen_opacity(layer: &CALayer) -> f32 {
    unsafe { layer.presentationLayer() }.map_or(layer.opacity(), |shown| shown.opacity())
}

fn on_screen_path(layer: &CAShapeLayer) -> Option<Retained<CGPath>> {
    let shown = unsafe { layer.presentationLayer() }
        // The presentation copy of a shape layer is a shape layer.
        .and_then(|shown| unsafe { (*(&*shown as *const CALayer as *const CAShapeLayer)).path() });
    shown.or_else(|| layer.path())
}

/// Core Foundation objects are Objective-C objects, which is what animation
/// values take.
fn cf_as_object(path: &CGPath) -> &AnyObject {
    unsafe { &*(path as *const CGPath as *const AnyObject) }
}

pub fn resources_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.parent()?.join("Resources"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_of_a_shell_command_is_found_in_utf16() {
        let range = program("$ npm run build").unwrap();
        assert_eq!((range.location, range.length), (2, 3));
        let range = program("$   é-tool --x").unwrap();
        assert_eq!((range.location, range.length), (4, 6));
        assert!(program("Edit: ~/src/main.rs").is_none());
        assert!(program("$ ").is_none());
    }
}
