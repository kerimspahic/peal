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
use objc2::{AnyThread, ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSBackingStoreType,
    NSBezelStyle, NSBitmapImageFileType, NSBitmapImageRep, NSButton, NSColor, NSControl,
    NSControlSize, NSControlStateValueOff, NSControlStateValueOn, NSDragOperation,
    NSDraggingContext, NSDraggingInfo, NSDraggingItem, NSDraggingSession, NSDraggingSource,
    NSEvent, NSEventType, NSFilePromiseReceiver, NSFocusRingType, NSFont, NSFontAttributeName,
    NSFontWeightBold, NSFontWeightRegular, NSFontWeightSemibold, NSForegroundColorAttributeName,
    NSGlassEffectView, NSImage, NSImageScaling, NSImageSymbolConfiguration, NSImageView,
    NSLineBreakMode, NSMainMenuWindowLevel, NSMenu, NSMenuItem, NSPanel, NSPasteboard,
    NSPasteboardItem, NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeString,
    NSPasteboardTypeTIFF, NSPasteboardURLReadingFileURLsOnlyKey, NSPasteboardWriting,
    NSPopUpButton, NSResponder, NSScreen, NSScrollView, NSScrollerStyle, NSSegmentSwitchTracking,
    NSSegmentedControl, NSSound, NSStringDrawing, NSSwitch, NSTextAlignment, NSTextField,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowOrderingMode, NSWindowStyleMask, NSWorkspace,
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
    NSValueCATransform3DAdditions, kCAAlignmentCenter, kCAAlignmentLeft, kCACornerCurveContinuous,
    kCAFillModeBackwards, kCAGravityResizeAspect, kCAGravityResizeAspectFill, kCALineCapRound,
    kCALineJoinRound, kCAMediaTimingFunctionEaseInEaseOut, kCAMediaTimingFunctionEaseOut,
    kCAMediaTimingFunctionLinear, kCATransitionFromBottom, kCATransitionFromTop, kCATransitionPush,
};

use peal_proto::Decision;

use crate::banner::{Activate, Banner, Glyph, Image, Origin, Sound};
use crate::claude::{self, Ask, Kind, TodoState};
use crate::config::{self, Accent, Change, Config, NoNotch, OpenOn, Rule, Switch, Theme};
use crate::guard::Lane;
use crate::panel_view::{self, AlikeView, ApprovalView, MusicView, PanelView, RowView, Tab, Tone};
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
/// A session row before its command and buttons: name, title and status.
const ROW_HEAD: CGFloat = 58.0;
const COMPACT_ROW: CGFloat = 38.0;
const COMPACT_GAP: CGFloat = 6.0;
/// Under a request that can't be undone: what it would lose.
const LOSES_LINE: CGFloat = 20.0;
/// The model and subagent chips beside a row's name.
const CHIP_HEIGHT: CGFloat = 18.0;
pub const ARRIVAL_WIDTH: CGFloat = 360.0;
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

/// How long an arrival stays down. A finished session is news, not a
/// question, so it goes quickly; anything that may need you stays longer.
pub fn arrival_time(origin: Origin) -> Duration {
    match origin {
        Origin::Claude(Kind::Finished) => Duration::from_secs(2),
        _ => Duration::from_secs(4),
    }
}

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
}

#[derive(Debug, Clone)]
pub enum Action {
    ShowClaude,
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
    Sound(usize, usize),
    Preview(usize),
    /// General, or Guard.
    SettingsPage(usize),
    /// A lane, and the rule picked for it.
    Guard(usize, usize),
    Reveal,
    Quit,
    Update,
    ReleaseNotes,
    ShowNew,
    /// A project chip, by its place in the list.
    DispatchProject(usize),
    /// A saved prompt, put in the field.
    DispatchPreset(String),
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
    /// A row's helpers chip, opened or closed.
    ToggleHelpers(String),
    /// A row's moon: wake me on it, or off.
    Wake(String),
    StopWake,
    SlowAfter(usize),
    /// The programs never reported, as typed.
    Ignore(String),
}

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
    Quit,
    Update,
    ReleaseNotes(String),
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

/// The sound rows, in order; a popup's tag indexes this.
const SOUND_KINDS: [Kind; 5] = [
    Kind::Approval,
    Kind::Question,
    Kind::Waiting,
    Kind::Finished,
    Kind::Subagent,
];
const OPEN_ON: [OpenOn; 3] = [OpenOn::Hover, OpenOn::Click, OpenOn::Shortcut];
const NO_NOTCH: [NoNotch; 2] = [NoNotch::Pill, NoNotch::Banners];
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
                crate::notch_event(Event::HeldClick(event.locationInWindow()));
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
            crate::notch_event(Event::Key(event.keyCode()));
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
    }
);

define_class!(
    /// A session row: a click anywhere outside its buttons opens the row, or
    /// the session when the row has nothing more to show. Its identifier is
    /// the session's ID.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PealRowView"]
    struct PealRowView;

    unsafe impl NSObjectProtocol for PealRowView {}

    impl PealRowView {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            let id: Option<Retained<NSString>> = unsafe { msg_send![self, identifier] };
            if let Some(id) = id {
                crate::notch_event(Event::Action(Action::Row(id.to_string())));
            }
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
    }
);

define_class!(
    /// The target of every button in the panel.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PealNotchActions"]
    struct Actions;

    unsafe impl NSObjectProtocol for Actions {}

    impl Actions {
        #[unsafe(method(showClaude:))]
        fn show_claude(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::ShowClaude));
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
            if let Some((session, Some(request))) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::Allow(session, request)));
            }
        }
        #[unsafe(method(allowAll:))]
        fn allow_all(&self, sender: &NSButton) {
            let mark: Option<Retained<NSString>> = unsafe { msg_send![sender, identifier] };
            let Some(mark) = mark else {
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
            if let Some((session, Some(request))) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::AllowAlways(session, request)));
            }
        }
        #[unsafe(method(answerQuestion:))]
        fn answer_question(&self, sender: &NSButton) {
            if let Some((session, Some(request))) = drawn_for(sender) {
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
            if let Some((session, Some(request))) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::ApproveAcceptEdits(session, request)));
            }
        }
        #[unsafe(method(keepPlanning:))]
        fn keep_planning(&self, sender: &NSButton) {
            if let Some((session, Some(request))) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::KeepPlanning(session, request)));
            }
        }
        #[unsafe(method(deny:))]
        fn deny(&self, sender: &NSButton) {
            if let Some((session, Some(request))) = drawn_for(sender) {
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
        #[unsafe(method(toggleHelpers:))]
        fn toggle_helpers(&self, sender: &NSButton) {
            if let Some((session, _)) = drawn_for(sender) {
                crate::notch_event(Event::Action(Action::ToggleHelpers(session)));
            }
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
        #[unsafe(method(dispatchPreset:))]
        fn dispatch_preset(&self, sender: &NSButton) {
            crate::notch_event(Event::Action(Action::DispatchPreset(
                sender.title().to_string(),
            )));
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
            crate::notch_event(Event::Action(Action::ShowClaude));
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
        fn pick_settings_page(&self, sender: &NSSegmentedControl) {
            crate::notch_event(Event::Action(Action::SettingsPage(sender.selectedSegment().max(0) as usize)));
        }
        #[unsafe(method(pickGuard:))]
        fn pick_guard(&self, sender: &NSSegmentedControl) {
            crate::notch_event(Event::Action(Action::Guard(
                sender.tag().max(0) as usize,
                sender.selectedSegment().max(0) as usize,
            )));
        }
        #[unsafe(method(pickNoNotch:))]
        fn pick_no_notch(&self, sender: &NSSegmentedControl) {
            crate::notch_event(Event::Action(Action::NoNotch(sender.selectedSegment().max(0) as usize)));
        }
        #[unsafe(method(pickSound:))]
        fn pick_sound(&self, sender: &NSPopUpButton) {
            let item = sender.indexOfSelectedItem().max(0) as usize;
            crate::notch_event(Event::Action(Action::Sound(sender.tag().max(0) as usize, item)));
        }
        #[unsafe(method(previewSound:))]
        fn preview_sound(&self, sender: &NSButton) {
            crate::notch_event(Event::Action(Action::Preview(sender.tag().max(0) as usize)));
        }
        #[unsafe(method(revealConfig:))]
        fn reveal_config(&self, _sender: &AnyObject) {
            crate::notch_event(Event::Action(Action::Reveal));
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
    }
);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Closed,
    Arrival,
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
    top_center: CGPoint,
    notch_width: CGFloat,
    height: CGFloat,
    mode: Mode,
    model: NotchModel,
    panel_model: PanelModel,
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
    /// Keep awake's choices show under the tabs.
    awake_strip: bool,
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
    /// The session whose row is open on its trail and plan.
    expanded: Option<String>,
    /// The usage strip shows under the tabs.
    usage_strip: bool,
    /// Where a click made while the panel opened was aimed, in the clip's
    /// coordinates once laid out.
    held_click: Option<CGPoint>,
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
    /// Rows whose helpers chip is open.
    helpers_open: Vec<String>,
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
        eprintln!(
            "peal-agent: notch {notch_width}×{height} pt on a {}×{} screen",
            frame.size.width, frame.size.height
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
            top_center,
            notch_width,
            height,
            mode: Mode::Closed,
            model: NotchModel::Idle,
            panel_model: PanelModel::default(),
            shown: None,
            body,
            inside: false,
            hover: 0,
            acted: None,
            arrival: 0,
            arrival_due: Instant::now(),
            arrival_held: None,
            arrival_target: None,
            countdown: None,
            generation: Rc::default(),
            elapsed: None,
            drawn_rows: Vec::new(),
            tick: 0,
            selected: None,
            too_long: Vec::new(),
            scrolled: Vec::new(),
            answering: Vec::new(),
            awake_strip: false,
            awake_line,
            compose: Compose::default(),
            keyboard: false,
            config: Config::default(),
            settings_page: 0,
            update: None,
            update_failed: None,
            expanded: None,
            usage_strip: false,
            held_click: None,
            shelf: Shelf::load(),
            drop_hover: false,
            sliver_drawn: None,
            wings_shown: false,
            thumbs: RefCell::default(),
            helpers_open: Vec::new(),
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
        if self.mode == Mode::Closed && self.is_idle(self.body) {
            self.panel.setIgnoresMouseEvents(self.ignores_mouse(true));
        }
        self.restyle();
        if self.mode == Mode::Settings {
            self.show_settings();
        }
    }

    /// A newer release turned up.
    pub fn offer_update(&mut self, version: String) {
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
        self.panel_model = panel.clone();
        let model_changed = *model != self.model || awake_before.is_some() != panel.awake.is_some();
        self.model = model.clone();
        match self.mode {
            Mode::Closed if model_changed => self.show_closed(),
            // The form keeps what you typed: only its own buttons redraw it.
            Mode::Open(Tab::New) => {}
            Mode::Open(tab) => self.show_open(tab, false),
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
            }
            Event::Moved => {
                if self.config.notch.open_on == OpenOn::Hover && self.can_open() {
                    self.open(None);
                } else if self.mode == Mode::Arrival {
                    self.hold_arrival();
                }
            }
            Event::Exited => {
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
            // You clicked into another app: it has the keyboard again.
            Event::ResignedKey => {
                if self.keyboard {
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
                    && self.mode != Mode::Open(Tab::New)
                {
                    self.close();
                }
            }
            Event::ArrivalDone(arrival) => {
                if arrival == self.arrival
                    && self.mode == Mode::Arrival
                    && self.arrival_held.is_none()
                {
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
        if pick.is_none() && !working.is_empty() && !self.keyboard {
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
        self.held_click = Some(CGPoint::new(
            at.x + (seen.x - at.x - t.m41) / scale(t.m11),
            at.y + (seen.y - at.y - t.m42) / scale(t.m22),
        ));
    }

    /// The held click, done on what is there now that the panel has landed.
    fn release_click(&mut self) {
        let Some(point) = self.held_click.take() else {
            return;
        };
        let Some((content, _)) = self.content.as_ref().filter(|_| self.is_open()) else {
            return;
        };
        let mut hit = content.hitTest(point);
        while let Some(view) = hit {
            if view.isKindOfClass(NSButton::class()) {
                let _: () = unsafe { msg_send![&*view, performClick: None::<&AnyObject>] };
                return;
            }
            if view.isKindOfClass(PealRowView::class()) {
                let id: Option<Retained<NSString>> = unsafe { msg_send![&*view, identifier] };
                if let Some(id) = id {
                    crate::notch_event(Event::Action(Action::Row(id.to_string())));
                }
                return;
            }
            hit = unsafe { view.superview() };
        }
    }

    /// A new event drops down for a few seconds, then folds into its wing.
    /// With the panel open, the new row is already there. The caller plays
    /// the sound, once for the notch and every pill.
    pub fn arrive(&mut self, banner: &Banner) {
        if self.is_open() {
            return;
        }
        self.arrival = token();
        self.mode = Mode::Arrival;
        let hold = arrival_time(banner.origin);
        self.arrival_due = Instant::now() + hold;
        self.arrival_held = None;
        self.arrival_target = banner.activate.clone();
        let picture = picture(banner, &self.claude_glyph, &self.default_glyph);
        let body = Body {
            width: ARRIVAL_WIDTH,
            height: self.height + ARRIVAL_DEPTH,
            radius: ARRIVAL_RADIUS,
        };
        let content = self.arrival_view(
            body,
            &banner.title,
            &banner.line(),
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
        if let Some(bar) = &self.countdown {
            let now = bar.convertTime_fromLayer(CACurrentMediaTime(), None);
            bar.setSpeed(0.0);
            bar.setTimeOffset(now);
        }
    }

    /// Picks the countdown up where it stopped.
    fn release_arrival(&mut self) {
        let Some(held) = self.arrival_held.take() else {
            return;
        };
        if self.mode != Mode::Arrival {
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
        !self.is_open() && self.model != NotchModel::Idle && self.over_wings()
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
            } else {
                Tab::Claude
            }
        });
        let force = self.mode != Mode::Open(tab);
        if self.mode == Mode::Settings || self.mode == Mode::Open(Tab::New) {
            self.release_keyboard();
        }
        self.mode = Mode::Open(tab);
        self.show_open(tab, force);
    }

    fn close(&mut self) {
        self.mode = Mode::Closed;
        self.release_keyboard();
        self.show_closed();
    }

    /// The shortcut opens the Claude tab with the keyboard on the oldest
    /// request, and takes key focus without activating Peal, so the app you
    /// were in stays in front.
    fn open_for_keyboard(&mut self) {
        self.select(panel_view::first_selection(&self.panel_model));
        self.mode = Mode::Open(Tab::Claude);
        self.show_open(Tab::Claude, true);
        self.take_keyboard();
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
        self.mode = Mode::Open(Tab::New);
        self.show_open(Tab::New, true);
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
            Mode::Open(Tab::New) => self.redraw_new(),
            Mode::Open(tab) => self.show_open(tab, true),
            _ => {}
        }
    }

    fn redraw_new(&mut self) {
        self.show_open(Tab::New, true);
        self.focus_prompt();
    }

    /// How starting a dispatched session went. Started, it shows up in the
    /// Claude tab within a second or two, as its first hooks arrive.
    pub fn dispatched(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.compose.error = None;
                if let Some(field) = &self.compose.prompt {
                    field.setStringValue(ns_string!(""));
                }
                if self.mode == Mode::Open(Tab::New) {
                    self.open(Some(Tab::Claude));
                }
            }
            Err(error) => {
                self.compose.error = Some(error);
                if self.mode == Mode::Open(Tab::New) {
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
        match code {
            KEY_UP | KEY_DOWN if self.mode == Mode::Open(Tab::Claude) => {
                let next = match self.selection() {
                    Some(selected) => {
                        panel_view::step(&self.panel_model, &selected, code == KEY_UP)
                    }
                    None => panel_view::first_selection(&self.panel_model),
                };
                if next != self.selection() {
                    self.select(next);
                    self.show_open(Tab::Claude, true);
                }
            }
            // Only the session the keyboard is on: if it was answered
            // elsewhere, Return does nothing until you pick another.
            KEY_1 | KEY_2 | KEY_3 | KEY_4 => {
                let selected = self.selection()?;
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
                let selected = self.selection()?;
                let request = self.selected.as_ref()?.1?;
                // A question has no answer Return could stand for, only a
                // step past the options picked.
                if matches!(self.row(&selected)?.ask, Some(Ask::Questions(_))) {
                    return self.act(Action::QuestionNext(selected, request));
                }
                let effect = self.answer(&selected, request, Decision::Allow);
                // The model is from before the answer: the same session
                // still waiting on another call counts too.
                let more = panel_view::shown(&self.panel_model)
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
        self.acted = Some(Instant::now());
        match action {
            Action::ShowClaude => self.open(Some(Tab::Claude)),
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
                    session: row.in_extension.then_some(row.id),
                    tty: None,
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
                // Only the requests still on screen; the rest were answered
                // elsewhere meanwhile.
                let members: Vec<(String, u64)> = members
                    .into_iter()
                    .filter(|(id, request)| self.answer(id, *request, Decision::Allow).is_some())
                    .collect();
                return (!members.is_empty()).then_some(Effect::AnswerAll(members));
            }
            Action::UsageMenu => {
                self.usage_strip = !self.usage_strip;
                self.awake_strip = false;
                self.redraw_open();
                return self.usage_strip.then_some(Effect::FetchUsage);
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
            }
            Action::Toggle(index, on) => {
                return self.change(Change::Switch(*Switch::ALL.get(index)?, on));
            }
            Action::OpenOn(index) => return self.change(Change::OpenOn(*OPEN_ON.get(index)?)),
            Action::NoNotch(index) => return self.change(Change::NoNotch(*NO_NOTCH.get(index)?)),
            Action::Theme(index) => return self.change(Change::Theme(*Theme::ALL.get(index)?)),
            Action::Accent(index) => return self.change(Change::Accent(*ACCENTS.get(index)?)),
            Action::Sound(kind, item) => {
                let kind = *SOUND_KINDS.get(kind)?;
                let name = sound_choices().nth(item)?;
                let effect = self.change(Change::Sound(kind, name.into()));
                play(self.config.sounds.sound(kind));
                return effect;
            }
            Action::Preview(kind) => play(self.config.sounds.sound(*SOUND_KINDS.get(kind)?)),
            Action::SettingsPage(page) => {
                self.settings_page = page.min(2);
                self.show_settings();
            }
            Action::Guard(lane, choice) => {
                let lane = *Lane::ALL.get(lane)?;
                let rule = *guard_rules(lane).get(choice)?;
                return self.change(Change::Guard(lane, rule));
            }
            Action::Reveal => return Some(Effect::RevealConfig),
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
            Action::ShowNew => self.open_new(),
            Action::ShowShelf => self.open(Some(Tab::Shelf)),
            Action::ToggleHelpers(id) => {
                if let Some(at) = self.helpers_open.iter().position(|open| *open == id) {
                    self.helpers_open.remove(at);
                } else {
                    self.helpers_open.push(id);
                }
                self.redraw_open();
            }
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
                self.thumbs.borrow_mut().remove(&id);
                self.shelf_changed();
            }
            Action::DispatchProject(index) => {
                self.compose.project = index;
                self.redraw_new();
            }
            Action::DispatchPreset(prompt) => {
                if let Some(field) = &self.compose.prompt {
                    field.setStringValue(&NSString::from_str(&prompt));
                }
                self.focus_prompt();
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
                if prompt.is_empty() {
                    return None;
                }
                return Some(Effect::Dispatch {
                    folder: folder.clone(),
                    prompt: prompt.to_string(),
                    mode: crate::dispatch::MODES.get(self.compose.mode)?.1,
                    worktree: self.compose.separate,
                });
            }
            Action::AwakeMenu => {
                self.awake_strip = !self.awake_strip;
                self.usage_strip = false;
                self.redraw_open();
            }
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
                self.awake_strip = false;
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
            || (decision != Decision::Deny && self.too_long.iter().any(|long| long == id))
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
        if self.restyle() && self.mode == Mode::Settings {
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
        match self.model.clone() {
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

    /// The sliver under the closed notch, with the items in transit and,
    /// while something is dragged over, a slot for it. Its width, if it
    /// shows. Left as it is when nothing in it changed, so an item isn't
    /// replaced under the cursor, nor one being dragged out.
    fn show_sliver(&mut self) -> Option<CGFloat> {
        if self.shelf.prune() {
            self.shelf.save();
        }
        let ids: Vec<u64> = self.shelf.transit().map(|item| item.id).collect();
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

    /// Rebuilds the panel only when what it says has changed, so a click is
    /// never lost to a button being replaced underneath it.
    fn show_open(&mut self, tab: Tab, force: bool) {
        let mut view = panel_view::view(
            &self.panel_model,
            tab,
            self.selection().as_deref(),
            self.expanded.as_deref(),
        );
        self.dress_rows(&mut view);
        if !force && self.shown.as_ref().map(structure) == Some(structure(&view)) {
            return;
        }
        if !force && self.redraw_rows(&view) {
            self.shown = Some(view);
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

    /// What only the notch knows about each row: whether its helpers are
    /// open, whether the Guard trace is on, and wake me.
    fn dress_rows(&self, view: &mut PanelView) {
        let wake = self.panel_model.wake.as_ref().map(|(id, _, _)| id.as_str());
        for row in &mut view.rows {
            row.helpers_open = !row.helpers.is_empty() && self.helpers_open.contains(&row.id);
            if !row.helpers.is_empty()
                && let Some(chip) = &mut row.subagents
            {
                chip.push_str(if row.helpers_open { " ⌃" } else { " ⌄" });
            }
            if !self.config.guard.trace || row.compact {
                row.guarded = None;
            }
            row.wake = match wake {
                Some(woken) if woken == row.id => Some(true),
                _ if !row.compact && row.mid_turn && row.approval.is_none() => Some(false),
                _ => None,
            };
            // What got through the wait, a request for Touch ID, isn't dimmed.
            row.dimmed = wake.is_some_and(|woken| woken != row.id) && row.approval.is_none();
        }
    }

    fn show_settings(&mut self) {
        self.mode = Mode::Settings;
        self.selected = None;
        let (content, height) = match self.settings_page {
            1 => self.guard_view(),
            2 => self.commands_view(),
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
        let shrinking = to.width < from.width || to.height < from.height;
        self.panel
            .setIgnoresMouseEvents(shrinking || self.ignores_mouse(idle));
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
            Right::Awake(minutes) => self.show_awake_minutes(minutes),
            Right::Meter | Right::Paused => self.hide_status(),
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
        };
        unsafe {
            self.icon
                .setContents(contents.as_deref().map(|i| i.as_ref()))
        };
        self.icon.setBackgroundColor(Some(&rgb(ART_PLACEHOLDER)));
        unsafe { self.icon.setContentsGravity(kCAGravityResizeAspectFill) };
        // A clay ring while it needs you; otherwise a hairline, so dark art
        // doesn't vanish into the black. The cup is a glyph, not a picture:
        // no tile behind it.
        if matches!(left, Left::Awake | Left::Asleep) {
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

    /// Keep awake's minutes left, alone in the right wing, in the quiet
    /// colour: `14m`, `1h 42m`, or `on` when it has no end.
    fn show_awake_minutes(&self, minutes: Option<u64>) {
        self.hide_status();
        let text = match minutes {
            Some(m) if m < 60 => format!("{m}m"),
            Some(m) if m % 60 == 0 => format!("{}h", m / 60),
            Some(m) => format!("{}h {}m", m / 60, m % 60),
            None => "on".into(),
        };
        let count = &self.status.count;
        self.place_text(
            count,
            &text,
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
            p.primary,
            rect(x, top - 19.0, w, 17.0),
        ));
        view.addSubview(&self.label(
            line,
            12.0,
            Weight::Regular,
            p.secondary,
            rect(x, top - 37.0, w, 16.0),
        ));
        view.addSubview(&self.countdown_line(body, hold));
        view
    }

    /// The toast's timer: a straight line on the bottom edge, from corner to
    /// corner. It sits inside the shape's mask, so the rounded corners cut
    /// its ends off rather than bending it. It runs out from the right.
    fn countdown_line(&mut self, body: Body, hold: Duration) -> Retained<NSView> {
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
            run_down.setFromValue(Some(NSNumber::new_f64(1.0).as_ref()));
            run_down.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
            run_down.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(
                kCAMediaTimingFunctionLinear,
            )));
        }
        run_down.setDuration(hold.as_secs_f64());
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

    /// `arrived` names the rows that are new while the panel is open; they
    /// slide in, since an arrival can't drop down over an open panel.
    /// `opening` lands every row in turn, a beat apart.
    fn panel_view(
        &mut self,
        view: &PanelView,
        arrived: &[&str],
        opening: bool,
    ) -> (Retained<NSView>, CGFloat) {
        let content = self.blank_canvas();
        let left = EAR + 16.0;
        let width = PANEL_WIDTH - 32.0;
        let mut y = CANVAS_HEIGHT - self.height - 8.0 - 28.0;

        let waiting = self
            .panel_model
            .sessions
            .iter()
            .filter(|s| s.state == SessionState::Waiting)
            .count();
        let playing = view.music.as_ref().is_some_and(|m| m.playing);
        let claude = self.tab(
            "Claude Code",
            sel!(showClaude:),
            view.tab == Tab::Claude,
            (waiting > 0).then_some(waiting),
            false,
            CGPoint::new(left, y),
        );
        let next = left + claude.frame().size.width + 4.0;
        content.addSubview(&claude);
        let music = self.tab(
            "Music",
            sel!(showMusic:),
            view.tab == Tab::Music,
            None,
            playing,
            CGPoint::new(next, y),
        );
        let next = next + music.frame().size.width + 4.0;
        content.addSubview(&music);
        let new = self.tab(
            "New session",
            sel!(showNew:),
            view.tab == Tab::New,
            None,
            false,
            CGPoint::new(next, y),
        );
        let next = next + new.frame().size.width + 4.0;
        content.addSubview(&new);
        content.addSubview(&self.tab(
            "Shelf",
            sel!(showShelf:),
            view.tab == Tab::Shelf,
            None,
            false,
            CGPoint::new(next, y),
        ));
        self.toolbar(&content, left, width, view.usage.as_ref());
        y -= 10.0;
        if self.awake_strip {
            y = self.awake_strip(&content, left, width, y);
        }
        if let Some(usage) = view.usage.as_ref().filter(|_| self.usage_strip) {
            y = self.usage_strip(&content, usage, left, width, y);
        }
        if let Some((name, held)) = view.wake.as_ref().filter(|_| view.tab == Tab::Claude) {
            y = self.wake_strip(&content, name, *held, left, width, y);
        }

        self.elapsed = None;
        self.drawn_rows.clear();
        self.too_long.clear();
        let read: Vec<(String, CGFloat)> = std::mem::take(&mut self.scrolled)
            .into_iter()
            .map(|(key, scroll)| (key, from_top(&scroll)))
            .collect();
        y = match view.tab {
            Tab::Claude => {
                let (y, too_long, scrolled, drawn) =
                    self.claude_tab(&content, view, arrived, opening, left, width, y, &read);
                self.too_long = too_long;
                self.scrolled = scrolled;
                self.drawn_rows = drawn;
                y
            }
            Tab::Music => self.music_tab(&content, view.music.as_ref(), left, width, y),
            Tab::New => self.new_tab(&content, left, width, y),
            Tab::Shelf => self.shelf_tab(&content, left, width, y),
        };
        (content, CANVAS_HEIGHT - y + 16.0)
    }

    /// Every item on the shelf: those in transit, then the pinned ones,
    /// which stay until unpinned or removed.
    fn shelf_tab(
        &mut self,
        content: &NSView,
        left: CGFloat,
        width: CGFloat,
        y: CGFloat,
    ) -> CGFloat {
        let p = self.palette;
        if self.shelf.prune() {
            self.shelf.save();
        }
        let mut y = y - 4.0;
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
            y -= 26.0;
            content.addSubview(&self.label(
                "Drag a file onto the notch to hold it here.",
                13.0,
                Weight::Regular,
                p.secondary,
                rect(left + 4.0, y, width - 8.0, 18.0),
            ));
            y -= 18.0;
            content.addSubview(&self.label(
                "It goes once dragged out. Pin it to keep it.",
                12.0,
                Weight::Regular,
                p.secondary,
                rect(left + 4.0, y, width - 8.0, 16.0),
            ));
            return y - 4.0;
        }
        let transit: Vec<shelf::Item> = self.shelf.transit().cloned().collect();
        let pinned: Vec<shelf::Item> = self.shelf.pinned().cloned().collect();
        for (heading, items) in [("In transit", transit), ("Pinned", pinned)] {
            if items.is_empty() {
                continue;
            }
            y -= 18.0;
            content.addSubview(&self.heading(heading, rect(left + 4.0, y, width - 8.0, 14.0)));
            y -= 4.0;
            for item in &items {
                y -= SHELF_ROW;
                content.addSubview(&self.shelf_row(item, rect(left, y, width, SHELF_ROW)));
                y -= 4.0;
            }
            y -= 4.0;
        }
        y
    }

    /// An item in the sliver: its picture, with remove and copy on hover.
    fn shelf_tile(&self, item: &shelf::Item, frame: CGRect) -> Retained<NSView> {
        let p = self.palette;
        let tile = self.shelf_item(item, frame);
        self.fill_view(&tile, p.raised, 9.0);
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
        tile.setToolTip(Some(&NSString::from_str(&name)));
        for (symbol, description, action, x) in [
            ("xmark", "Remove", sel!(removeItem:), 3.0),
            ("doc.on.doc", "Copy", sel!(copyItem:), TILE_WIDTH - 21.0),
        ] {
            let button = self.item_button(&tile, symbol, description, action);
            button.setFrame(rect(x, TILE_HEIGHT - 21.0, 18.0, 18.0));
            if let Some(layer) = button.layer() {
                layer.setBackgroundColor(Some(&rgb(0x3A3A3C)));
                layer.setCornerRadius(9.0);
            }
            button.setHidden(true);
            let _: () = unsafe { msg_send![&*button, setIdentifier: ns_string!("hover")] };
            tile.addSubview(&button);
        }
        let tracking = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                CGRect::ZERO,
                NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&tile),
                None,
            )
        };
        tile.addTrackingArea(&tracking);
        Retained::into_super(tile)
    }

    /// An item in the Shelf tab: its picture, name and kind, and what can be
    /// done with it.
    fn shelf_row(&self, item: &shelf::Item, frame: CGRect) -> Retained<NSView> {
        let p = self.palette;
        let row = self.shelf_item(item, frame);
        self.fill_view(&row, p.row, p.row_radius);
        let height = frame.size.height;
        let thumb = self.image_view(Some(&self.thumbnail(item)), rect(8.0, 6.0, 32.0, 32.0), 6.0);
        if !shelf::is_picture(&item.path)
            && let Some(layer) = thumb.layer()
        {
            layer.setBackgroundColor(None);
            layer.setBorderWidth(0.0);
        }
        row.addSubview(&thumb);
        let buttons: [(&str, &str, Sel, bool); 4] = [
            if item.pinned {
                ("pin.slash", "Unpin", sel!(pinItem:), self.shelf.has_room())
            } else {
                ("pin", "Pin", sel!(pinItem:), self.shelf.can_pin())
            },
            ("doc.on.doc", "Copy", sel!(copyItem:), true),
            ("folder", "Show in Finder", sel!(revealItem:), true),
            ("xmark", "Remove", sel!(removeItem:), true),
        ];
        let mut x = frame.size.width - 8.0;
        for (symbol, description, action, enabled) in buttons.into_iter().rev() {
            x -= 28.0;
            let button = self.item_button(&row, symbol, description, action);
            button.setFrame(rect(x, (height - 26.0) / 2.0, 28.0, 26.0));
            button.setEnabled(enabled);
            button.setToolTip(Some(&NSString::from_str(description)));
            row.addSubview(&button);
        }
        let text_x = 50.0;
        let text_w = x - text_x - 8.0;
        let name = item
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = self.label(
            &name,
            13.0,
            Weight::Semibold,
            p.primary,
            rect(text_x, height / 2.0, text_w, 17.0),
        );
        title.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        row.addSubview(&title);
        row.addSubview(&self.label(
            &shelf::describe(&item.path),
            11.0,
            Weight::Regular,
            p.secondary,
            rect(text_x, height / 2.0 - 16.0, text_w, 14.0),
        ));
        Retained::into_super(row)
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

    /// Dispatch's form, in one box like a row: which project, what to do,
    /// and how much it may do without asking. Return in the field starts it.
    fn new_tab(&mut self, content: &NSView, left: CGFloat, width: CGFloat, y: CGFloat) -> CGFloat {
        const HEIGHT: CGFloat = 356.0;
        let p = self.palette;
        let typed = self
            .compose
            .prompt
            .as_ref()
            .map(|field| field.stringValue().to_string())
            .unwrap_or_default();
        let top = y - 4.0;
        content.addSubview(&self.box_view(
            rect(left, top - HEIGHT, width, HEIGHT),
            p.row,
            p.row_radius,
        ));
        let x0 = left + 12.0;
        let inner = width - 24.0;
        let mut y = top - 12.0;

        y -= 14.0;
        content.addSubview(&self.heading("Project", rect(x0, y, inner, 14.0)));
        y -= 36.0;
        if self.compose.projects.is_empty() {
            content.addSubview(&self.label(
                "No recent projects. Run Claude Code in one first.",
                12.0,
                Weight::Regular,
                p.secondary,
                rect(x0, y + 6.0, inner, 16.0),
            ));
        }
        let font = self.font(12.0, Weight::Semibold);
        let mut x = x0;
        for (index, folder) in self.compose.projects.iter().enumerate() {
            let name = crate::store::project_name(folder);
            let chip_w = text_width(&name, &font) + 24.0;
            if x + chip_w > x0 + inner {
                break;
            }
            let picked = index == self.compose.project;
            let chip = self.pill_button(
                &name,
                sel!(dispatchProject:),
                Some(p.inset.into()),
                if picked { p.primary } else { p.secondary },
                rect(x, y, chip_w, 28.0),
            );
            chip.setFont(Some(&font));
            if picked && let Some(layer) = chip.layer() {
                layer.setBorderWidth(1.5);
                layer.setBorderColor(Some(&rgb(p.primary)));
            }
            chip.setToolTip(Some(&NSString::from_str(folder)));
            mark(&chip, &index.to_string(), None);
            content.addSubview(&chip);
            x += chip_w + 6.0;
        }

        y -= 10.0 + 14.0;
        content.addSubview(&self.heading("What should it do?", rect(x0, y, inner, 14.0)));
        y -= 8.0 + 56.0;
        content.addSubview(&self.box_view(
            rect(x0, y, inner, 56.0),
            p.inset,
            10.0_f64.min(p.row_radius),
        ));
        let field = NSTextField::initWithFrame(
            NSTextField::alloc(self.mtm),
            rect(x0 + 10.0, y + 6.0, inner - 20.0, 44.0),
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
            cell.setWraps(true);
            cell.setScrollable(false);
        }
        field.setStringValue(&NSString::from_str(&typed));
        let target: &AnyObject = &self.actions;
        unsafe { field.setTarget(Some(target)) };
        unsafe { field.setAction(Some(sel!(dispatchStart:))) };
        content.addSubview(&field);

        y -= 8.0 + 24.0;
        let small = self.font(11.0, Weight::Semibold);
        let mut x = x0;
        for preset in PRESETS {
            let chip_w = text_width(preset, &small) + 22.0;
            if x + chip_w > x0 + inner {
                break;
            }
            let chip = self.pill_button(
                preset,
                sel!(dispatchPreset:),
                Some(p.inset.into()),
                p.secondary,
                rect(x, y, chip_w, 24.0),
            );
            chip.setFont(Some(&small));
            content.addSubview(&chip);
            x += chip_w + 6.0;
        }

        y -= 12.0 + 14.0;
        content.addSubview(&self.heading("Permissions", rect(x0, y, inner, 14.0)));
        y -= 8.0 + 30.0;
        // A segmented control drawn in the panel's own colours: the
        // system's is blue, and nothing else in the panel is.
        content.addSubview(&self.box_view(
            rect(x0, y, inner, 30.0),
            p.inset,
            8.0_f64.min(p.row_radius),
        ));
        let segment_w = (inner - 4.0) / crate::dispatch::MODES.len() as CGFloat;
        for (index, (label, _, _)) in crate::dispatch::MODES.iter().enumerate() {
            let picked = index == self.compose.mode;
            let segment = self.pill_button(
                label,
                sel!(dispatchMode:),
                picked.then_some(p.raised.into()),
                if picked { p.primary } else { p.secondary },
                rect(
                    x0 + 2.0 + segment_w * index as CGFloat,
                    y + 2.0,
                    segment_w,
                    26.0,
                ),
            );
            segment.setFont(Some(&font));
            if let Some(layer) = segment.layer() {
                layer.setCornerRadius(6.0_f64.min(p.row_radius));
            }
            mark(&segment, &index.to_string(), None);
            content.addSubview(&segment);
        }
        y -= 6.0 + 16.0;
        let hint = crate::dispatch::MODES
            .get(self.compose.mode)
            .map_or("", |(_, _, hint)| hint);
        content.addSubview(&self.label(
            hint,
            11.5,
            Weight::Regular,
            p.secondary,
            rect(x0, y, inner, 16.0),
        ));

        y -= 12.0 + 22.0;
        let separate = NSSwitch::initWithFrame(NSSwitch::alloc(self.mtm), rect(x0, y, 38.0, 22.0));
        separate.setState(if self.compose.separate {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        self.target(&separate, sel!(dispatchWorktree:));
        content.addSubview(&separate);
        let switch_label = "Work on a separate branch";
        let label_w = text_width(switch_label, &self.font(12.5, Weight::Regular)) + 6.0;
        content.addSubview(&self.label(
            switch_label,
            12.5,
            Weight::Regular,
            p.primary,
            rect(x0 + 46.0, y + 3.0, label_w, 16.0),
        ));
        let branch_hint = if self.compose.separate {
            "· in a worktree, so it can't edit under your editor"
        } else {
            "· edits your checkout directly"
        };
        content.addSubview(&self.label(
            branch_hint,
            11.5,
            Weight::Regular,
            p.secondary,
            rect(x0 + 46.0 + label_w, y + 3.5, inner - 46.0 - label_w, 16.0),
        ));

        y -= 12.0 + 30.0;
        let start = self.pill_button(
            "Start  ↩",
            sel!(dispatchStart:),
            Some(p.allow),
            p.allow_text,
            rect(x0, y, 86.0, 30.0),
        );
        content.addSubview(&start);
        let note = match (
            &self.compose.error,
            self.compose.projects.get(self.compose.project),
        ) {
            (Some(error), _) => Some((error.clone(), p.waiting_text)),
            (None, Some(folder)) => Some((
                format!("Runs headless in {}", home_relative(folder)),
                p.secondary,
            )),
            (None, None) => None,
        };
        if let Some((note, color)) = note {
            content.addSubview(&self.label(
                &note,
                11.5,
                Weight::Regular,
                color,
                rect(x0 + 98.0, y + 7.0, inner - 98.0, 16.0),
            ));
        }
        self.compose.prompt = Some(field);
        self.run_history(content, left, width, top - HEIGHT - 10.0)
    }

    /// Recent dispatched runs under the form, each with its way back in.
    fn run_history(
        &self,
        content: &NSView,
        left: CGFloat,
        width: CGFloat,
        mut y: CGFloat,
    ) -> CGFloat {
        const SHOWN: usize = 5;
        let p = self.palette;
        let runs = &self.panel_model.runs;
        if runs.is_empty() {
            return y;
        }
        y -= 4.0 + 14.0;
        content.addSubview(&self.heading("Recent", rect(left + 4.0, y, width, 14.0)));
        y -= 6.0;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        for run in runs.iter().take(SHOWN) {
            y -= 34.0;
            content.addSubview(&self.box_view(
                rect(left, y, width, 30.0),
                p.row,
                10.0_f64.min(p.row_radius),
            ));
            let running = run.ended.is_none();
            let status = if running {
                "Working".to_string()
            } else {
                let ago = Duration::from_secs(now.saturating_sub(run.ended.unwrap_or(run.started)));
                let ago = panel_view::age(ago);
                let what = if run.stopped { "Stopped" } else { "Done" };
                if ago == "just now" {
                    format!("{what} just now")
                } else {
                    format!("{what} {ago} ago")
                }
            };
            // The way back in: Stop while it runs, then Terminal and VS Code.
            let mut x = left + width - 8.0;
            let buttons: &[(&str, Sel)] = if running {
                &[("Stop", sel!(runStop:))]
            } else {
                &[
                    ("VS Code", sel!(runVsCode:)),
                    ("Terminal", sel!(runTerminal:)),
                ]
            };
            let small = self.font(11.5, Weight::Semibold);
            for (title, action) in buttons {
                let button_w = text_width(title, &small) + 20.0;
                x -= button_w;
                let button = self.pill_button(
                    title,
                    *action,
                    Some(p.inset.into()),
                    p.primary,
                    rect(x, y + 4.0, button_w, 22.0),
                );
                button.setFont(Some(&small));
                mark(&button, &run.session, None);
                content.addSubview(&button);
                x -= 4.0;
            }
            let status_w = text_width(&status, &self.font(11.5, Weight::Regular)) + 6.0;
            x -= status_w + 4.0;
            let state = self.label(
                &status,
                11.5,
                Weight::Regular,
                p.secondary,
                rect(x, y + 7.0, status_w, 16.0),
            );
            state.setAlignment(NSTextAlignment::Right);
            content.addSubview(&state);
            let name = format!(
                "{} · {}",
                crate::store::project_name(&run.project),
                run.prompt.lines().next().unwrap_or_default()
            );
            content.addSubview(&self.label(
                &name,
                12.5,
                Weight::Semibold,
                p.primary,
                rect(left + 10.0, y + 7.0, x - left - 16.0, 16.0),
            ));
        }
        y - 4.0
    }

    /// A section heading in a box: small capitals, as the panel's other
    /// labels go quiet next to them.
    fn heading(&self, text: &str, frame: CGRect) -> Retained<NSTextField> {
        self.label(
            &text.to_uppercase(),
            10.0,
            Weight::Semibold,
            self.palette.secondary,
            frame,
        )
    }

    /// Keep awake's choices, in a strip under the tabs: the cup opens it
    /// and a pick closes it. A menu would be a window of its own, and the
    /// panel closes behind it on hover.
    /// Wake me is on: whose news comes through, how many arrivals have
    /// waited, and a way to stop.
    fn wake_strip(
        &self,
        content: &NSView,
        name: &str,
        held: usize,
        left: CGFloat,
        width: CGFloat,
        y: CGFloat,
    ) -> CGFloat {
        const HEIGHT: CGFloat = 44.0;
        let p = self.palette;
        let top = y - 4.0;
        let strip = self.box_view(rect(left, top - HEIGHT, width, HEIGHT), p.row, p.row_radius);
        if let (Some(border), Some(layer)) = (p.row_border, strip.layer()) {
            layer.setBorderWidth(1.0);
            layer.setBorderColor(Some(&cg(border)));
        }
        let moon = self.symbol_button(
            "moon.fill",
            "Wake me",
            sel!(stopWake:),
            p.primary,
            rect(10.0, (HEIGHT - 26.0) / 2.0, 26.0, 26.0),
        );
        strip.addSubview(&moon);
        let stop_w = 64.0;
        let text_w = width - 44.0 - stop_w - 22.0;
        strip.addSubview(&self.label(
            &format!("Waking you when {name} is done"),
            13.0,
            Weight::Semibold,
            p.primary,
            rect(42.0, 22.0, text_w, 17.0),
        ));
        let note = match held {
            0 => "Everything else waits, unless it needs Touch ID".to_string(),
            1 => "1 arrival has waited · Touch ID still comes through".to_string(),
            n => format!("{n} arrivals have waited · Touch ID still comes through"),
        };
        strip.addSubview(&self.label(
            &note,
            11.0,
            Weight::Regular,
            p.secondary,
            rect(42.0, 6.0, text_w, 14.0),
        ));
        strip.addSubview(&self.pill_button(
            "Stop",
            sel!(stopWake:),
            Some(p.raised.into()),
            p.primary,
            rect(width - 10.0 - stop_w, (HEIGHT - 28.0) / 2.0, stop_w, 28.0),
        ));
        content.addSubview(&strip);
        top - HEIGHT - 4.0
    }

    fn awake_strip(&self, content: &NSView, left: CGFloat, width: CGFloat, y: CGFloat) -> CGFloat {
        const CAPTION: CGFloat = 22.0;
        const CHIPS: CGFloat = 36.0;
        let p = self.palette;
        let model = &self.panel_model;
        let current = model.awake.as_ref();
        let timed = matches!(current, Some(AwakeRow::Left { .. }));
        let busy: Vec<&SessionRow> = model
            .sessions
            .iter()
            .filter(|s| s.state != SessionState::Finished)
            .collect();
        let height = CAPTION
            + CHIPS
            + if timed { CHIPS } else { 0.0 }
            + if busy.is_empty() {
                0.0
            } else {
                CAPTION + CHIPS
            }
            + CAPTION
            + CHIPS
            + 4.0;
        let top = y - 4.0;
        content.addSubview(&self.box_view(
            rect(left, top - height, width, height),
            p.row,
            p.row_radius,
        ));
        let font = self.font(12.0, Weight::Semibold);
        let chips = |y: CGFloat, choices: Vec<(String, String, bool)>| {
            let mut x = left + 10.0;
            for (title, choice, on) in choices {
                // A chip that doesn't fit is cut short, down to 60 pt;
                // past that the row ends.
                let natural = text_width(&title, &font) + 24.0;
                let room = left + width - 10.0 - x;
                if room < natural.min(60.0) {
                    break;
                }
                let chip_w = natural.min(room);
                // The current choice is drawn like Allow: the one filled thing.
                let chip = self.pill_button(
                    &title,
                    sel!(keepAwake:),
                    Some(if on { p.allow } else { p.inset.into() }),
                    if on { p.allow_text } else { p.secondary },
                    rect(x, y, chip_w, 28.0),
                );
                chip.setFont(Some(&font));
                if let Some(cell) = chip.cell() {
                    cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                }
                mark(&chip, &choice, None);
                content.addSubview(&chip);
                x += chip_w + 6.0;
            }
        };
        // A heading on the left, and a quiet note on its right.
        let caption = |text: &str, note: Option<String>, y: CGFloat| {
            content.addSubview(&self.heading(text, rect(left + 12.0, y, width / 2.0, 14.0)));
            if let Some(note) = note {
                let label = self.label(
                    &note,
                    11.0,
                    Weight::Regular,
                    p.secondary,
                    rect(left + width / 2.0, y, width / 2.0 - 12.0, 14.0),
                );
                label.setAlignment(NSTextAlignment::Right);
                content.addSubview(&label);
            }
        };
        let choice = |title: &str, id: String, on: bool| (title.to_string(), id, on);

        let mut y = top - CAPTION;
        caption(
            "Keep it awake for",
            current.map(panel_view::awake_status),
            y,
        );
        y -= CHIPS - 2.0;
        let mut times = vec![choice("Off", "off".into(), current.is_none())];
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
            times.push(choice(title, format!("for:{secs}"), on));
        }
        times.push(choice(
            "Indefinitely",
            "always".into(),
            matches!(current, Some(AwakeRow::Always)),
        ));
        chips(y, times);
        if timed {
            y -= CHIPS;
            chips(
                y,
                [("+15 min", 900), ("+1 h", 3600), ("+4 h", 14400)]
                    .into_iter()
                    .map(|(title, secs)| choice(title, format!("add:{secs}"), false))
                    .collect(),
            );
        }
        if !busy.is_empty() {
            y -= CAPTION + 6.0;
            caption("Or until it finishes", None, y);
            y -= CHIPS - 2.0;
            let mut sessions: Vec<(String, String, bool)> = busy
                .iter()
                .map(|s| {
                    let on = matches!(current, Some(AwakeRow::Session(id, _)) if *id == s.id);
                    let name = crate::store::session_name(&s.folder, s.title.as_deref(), &s.id);
                    (name, format!("session:{}", s.id), on)
                })
                .collect();
            if busy.len() > 1 {
                let on = matches!(current, Some(AwakeRow::Sessions));
                sessions.insert(0, choice("Every session", "all".into(), on));
            }
            chips(y, sessions);
        }
        y -= CAPTION + 6.0;
        let power = model.power;
        let lid_note = if !model.lid_ready {
            Some("Asks for your password once".to_string())
        } else if model.lid == Lid::Off {
            None
        } else if model.lid == Lid::Charger && power.on_battery {
            Some("Paused on battery".to_string())
        } else {
            power
                .percent
                .filter(|_| power.on_battery)
                .map(|percent| format!("On battery · {percent}%"))
        };
        caption("With the lid closed", lid_note, y);
        y -= CHIPS - 2.0;
        chips(
            y,
            vec![
                choice("Off", "lid:off".into(), model.lid == Lid::Off),
                choice(
                    "On charger",
                    "lid:charger".into(),
                    model.lid == Lid::Charger,
                ),
                choice(
                    "On battery too",
                    "lid:battery".into(),
                    model.lid == Lid::Battery,
                ),
            ],
        );
        top - height - 10.0
    }

    /// The open panel's top row, either side of the camera, which holds
    /// nothing else once the wings have made way: the counts the right wing
    /// showed on the left, keep awake, settings and close on the right. The
    /// tabs get the row below to themselves.
    fn toolbar(&self, content: &NSView, left: CGFloat, width: CGFloat, usage: Option<&UsageView>) {
        let p = self.palette;
        let y = CANVAS_HEIGHT - self.height + (self.height - 28.0) / 2.0;
        let awake = self.panel_model.awake.as_ref();
        // The cup is the whole indicator: steaming while it keeps the Mac
        // awake. The time left is in the strip it opens. Heat waves need
        // macOS 14; before that, a filled cup.
        let hot = awake.is_some();
        let symbol = if hot && symbol_exists("cup.and.heat.waves.fill") {
            "cup.and.heat.waves.fill"
        } else if hot {
            "cup.and.saucer.fill"
        } else {
            "cup.and.saucer"
        };
        let cup = self.symbol_button(
            symbol,
            "Keep awake",
            sel!(awakeMenu:),
            if hot { p.primary } else { p.secondary },
            rect(left + width - 98.0, y, 30.0, 28.0),
        );
        cup.setToolTip(Some(&NSString::from_str(&panel_view::awake_tooltip(awake))));
        // The usage gauge sits left of the cup, and of its time left.
        let mut gauge_x = left + width - 132.0;
        // The time left, small and grey against the cup: there when you
        // look for it, never louder than the counts.
        if let Some(short) = awake.and_then(panel_view::awake_short) {
            let font = self.font(10.5, Weight::Regular);
            let text_w = text_width(&short, &font) + 6.0;
            let mid = CANVAS_HEIGHT - self.height / 2.0;
            let label = self.label(
                &short,
                10.5,
                Weight::Regular,
                p.secondary,
                rect(left + width - 96.0 - text_w, mid - 6.5, text_w, 13.0),
            );
            label.setAlignment(NSTextAlignment::Right);
            content.addSubview(&label);
            gauge_x -= text_w + 2.0;
        }
        content.addSubview(&cup);
        if let Some(usage) = usage {
            let frame = rect(gauge_x, y, 30.0, 28.0);
            let gauge = if self.usage_strip {
                self.box_view(frame, p.raised, 7.0)
            } else {
                let view = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
                view.setWantsLayer(true);
                view
            };
            gauge.addSubview(&self.dial(usage, 2.2, 1.6, false, rect(6.0, 5.0, 18.0, 18.0)));
            let button = self.new_button("", sel!(usageMenu:), rect(0.0, 0.0, 30.0, 28.0));
            button.setTransparent(true);
            button.setToolTip(Some(&NSString::from_str(&usage.tooltip)));
            gauge.addSubview(&button);
            content.addSubview(&gauge);
        }
        content.addSubview(&self.symbol_button(
            "gearshape",
            "Settings",
            sel!(showSettings:),
            p.secondary,
            rect(left + width - 64.0, y, 30.0, 28.0),
        ));
        content.addSubview(&self.symbol_button(
            "chevron.up",
            "Close Peal",
            sel!(close:),
            p.secondary,
            rect(left + width - 30.0, y, 30.0, 28.0),
        ));

        let count = |state| {
            self.panel_model
                .sessions
                .iter()
                .filter(|s| s.state == state)
                .count()
        };
        let counts = [
            (
                count(SessionState::Waiting),
                "waiting",
                Tone::Clay,
                p.waiting_text,
            ),
            (
                count(SessionState::Working),
                "working",
                Tone::Green,
                p.working_text,
            ),
        ];
        let font = self.font(LABEL_SIZE, Weight::Semibold);
        let camera = CANVAS_WIDTH / 2.0 - self.notch_width / 2.0 - 8.0;
        let mut x = left + 4.0;
        let mid = CANVAS_HEIGHT - self.height / 2.0;
        for (n, word, tone, color) in counts.into_iter().filter(|(n, ..)| *n > 0) {
            let text = format!("{n} {word}");
            let text_w = text_width(&text, &font);
            if x + DOT + MARK_GAP + text_w > camera {
                break;
            }
            content.addSubview(&self.mark_view(tone, rect(x, mid - DOT / 2.0, DOT, DOT)));
            x += DOT + MARK_GAP;
            content.addSubview(&self.label(
                &text,
                LABEL_SIZE,
                Weight::Semibold,
                color,
                rect(x - 2.0, mid - 7.0, text_w + 6.0, 14.0),
            ));
            x += text_w + 2.0 * PAIR_GAP;
        }
    }

    /// A tab that reports: the Claude tab carries a badge while something
    /// waits, the Music tab a small meter while a track plays. A transparent
    /// button on top takes the click.
    fn tab(
        &self,
        title: &str,
        action: Sel,
        selected: bool,
        badge: Option<usize>,
        meter: bool,
        at: CGPoint,
    ) -> Retained<NSView> {
        let p = self.palette;
        let font = self.font(13.0, Weight::Semibold);
        let text = text_width(title, &font);
        let badge_text = badge.map(|n| n.to_string());
        let badge_font = self.font(11.0, Weight::Bold);
        let badge_width = badge_text
            .as_deref()
            .map(|t| (text_width(t, &badge_font) + 10.0).max(18.0));
        let meter_width = 3.0 * 2.0 + 2.0 * 1.5;
        let mut width = 12.0 + text + 12.0;
        if let Some(w) = badge_width {
            width += 6.0 + w;
        }
        if meter {
            width += 6.0 + meter_width;
        }
        let height = 28.0;
        let view = if selected {
            self.box_view(
                rect(at.x, at.y, width, height),
                p.raised,
                p.button_radius.unwrap_or(height / 2.0),
            )
        } else {
            let view =
                NSView::initWithFrame(NSView::alloc(self.mtm), rect(at.x, at.y, width, height));
            view.setWantsLayer(true);
            view
        };
        let color = if selected { p.primary } else { p.secondary };
        view.addSubview(&self.label(
            title,
            13.0,
            Weight::Semibold,
            color,
            // A label pads its text by a few points each side.
            rect(9.0, (height - 17.0) / 2.0, text + 8.0, 17.0),
        ));
        let mut x = 12.0 + text + 6.0;
        if let (Some(layer), Some(label), Some(w)) = (view.layer(), badge_text, badge_width) {
            let pill = CALayer::new();
            pill.setFrame(rect(x, (height - 18.0) / 2.0, w, 18.0));
            pill.setCornerRadius(9.0);
            pill.setBackgroundColor(Some(&rgb(p.waiting)));
            let count = CATextLayer::new();
            set_font(&count, &badge_font);
            unsafe {
                count.setString(Some(NSString::from_str(&label).as_ref()));
                count.setAlignmentMode(kCAAlignmentCenter);
            }
            count.setForegroundColor(Some(&rgb(0x1A0F0A)));
            count.setContentsScale(self.scale());
            count.setFrame(rect(0.0, 2.0, w, 14.0));
            pill.addSublayer(&count);
            layer.addSublayer(&pill);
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
        view.addSubview(&button);
        view
    }

    #[allow(clippy::too_many_arguments)]
    fn claude_tab(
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
        let p = self.palette;
        let mut too_long = Vec::new();
        let mut scrolled = Vec::new();
        let mut drawn = Vec::new();
        if view.rows.is_empty() {
            y -= 30.0;
            content.addSubview(&self.label(
                "No Claude Code sessions right now",
                13.0,
                Weight::Regular,
                p.secondary,
                rect(left + 4.0, y + 6.0, width, 18.0),
            ));
            return (y, too_long, scrolled, drawn);
        }
        if let Some(alike) = view
            .alike
            .as_ref()
            .filter(|alike| alike.detail.chars().count() <= DETAIL_CHARS)
        {
            let strip = self.alike_strip(alike, rect(left, y, width, 0.0));
            if opening {
                rise(&strip, CONTENT_DELAY);
            }
            y = strip.frame().origin.y - 8.0;
            content.addSubview(&strip);
        }
        // Every row at one line of detail, then whatever the canvas has left
        // shared among the rows with a detail.
        let one_line: CGFloat = view
            .rows
            .iter()
            .map(|row| {
                if row.compact {
                    return COMPACT_ROW + COMPACT_GAP;
                }
                ROW_HEAD
                    + 8.0
                    + head_extra(row)
                    + expansion_height(row)
                    + if row.detail.is_some() { 36.0 } else { 0.0 }
                    + approval_height(row, self.question_step(row))
                    + run_bar_height(row)
                    + if row.loses.is_some() { LOSES_LINE } else { 0.0 }
                    + if row.covers.is_some() {
                        LOSES_LINE
                    } else {
                        0.0
                    }
            })
            .sum::<CGFloat>()
            + if view.more > 0 { 16.0 } else { 0.0 };
        let with_detail = view
            .rows
            .iter()
            .filter(|row| row.detail.is_some())
            .count()
            .max(1);
        let spare = (y - 24.0 - one_line).max(0.0);
        let lines = (1 + (spare / DETAIL_LINE / with_detail as CGFloat) as isize).min(DETAIL_LINES);
        let mut more = view.more;
        for (index, row) in view.rows.iter().enumerate() {
            // Full rows always fit; finished ones only while the canvas
            // has room, the rest join the count.
            if row.compact && y - COMPACT_ROW - 32.0 < 0.0 {
                more += view.rows.len() - index;
                break;
            }
            let mut height = if row.compact { COMPACT_ROW } else { ROW_HEAD };
            let key = request_key(&row.id, row.request);
            let place = read
                .iter()
                .find(|(read, _)| *read == key)
                .map_or(0.0, |(_, place)| *place);
            let question = self.question_text(row);
            let detail = question.as_deref().or(row.detail.as_deref()).map(|detail| {
                let prose = row.ask.is_some();
                self.detail_text(detail, width - 56.0 - 14.0 - 16.0, lines, place, prose)
            });
            if let Some(detail) = &detail {
                height += detail.height + 19.0;
                if detail.too_long && row.approval.is_some() {
                    too_long.push(row.id.clone());
                }
                if let Some(scroll) = &detail.scroll {
                    scrolled.push((key, scroll.clone()));
                }
            }
            height += approval_height(row, self.question_step(row))
                + run_bar_height(row)
                + expansion_height(row)
                + head_extra(row);
            if row.loses.is_some() {
                height += LOSES_LINE;
            }
            if row.covers.is_some() {
                height += LOSES_LINE;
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
            y -= if row.compact { COMPACT_GAP } else { 8.0 };
        }
        if more > 0 {
            y -= 16.0;
            content.addSubview(&self.label(
                &format!("+{more} more"),
                12.0,
                Weight::Regular,
                p.secondary,
                rect(left + 4.0, y, width, 16.0),
            ));
        }
        (y, too_long, scrolled, drawn)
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
        if shown.tab != Tab::Claude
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

    fn session_row(
        &self,
        row: &RowView,
        detail: Option<Detail>,
        selected: bool,
        frame: CGRect,
    ) -> Retained<NSView> {
        let p = self.palette;
        let clickable = row.open_label.is_some() || row.expandable();
        let view = self.row_box(frame, clickable.then_some(row.id.as_str()));
        if let Some(layer) = view.layer() {
            if selected {
                layer.setBorderWidth(1.5);
                layer.setBorderColor(Some(&rgb(p.secondary)));
            } else if let Some(border) = p.row_border {
                layer.setBorderWidth(1.0);
                layer.setBorderColor(Some(&cg(border)));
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
        let glyph = self.image_view(
            self.claude_glyph.as_deref(),
            rect(14.0, h - 13.0 - 32.0, 32.0, 32.0),
            8.0,
        );
        if row.tone == Tone::Clay
            && let Some(layer) = glyph.layer()
        {
            layer.setBorderWidth(1.5);
            layer.setBorderColor(Some(&rgb(p.waiting)));
        }
        view.addSubview(&glyph);
        // Started from the notch: a small arrow on the glyph's corner.
        if row.run.is_some() {
            let badge = self.box_view(
                rect(14.0 + 32.0 - 10.0, h - 13.0 - 32.0 - 3.0, 14.0, 14.0),
                Fill::from(p.primary),
                7.0,
            );
            badge.addSubview(&self.label(
                "↗",
                9.5,
                Weight::Bold,
                0x000000,
                rect(0.5, 0.0, 14.0, 13.0),
            ));
            if let Some(layer) = badge.layer() {
                layer.setBorderWidth(1.5);
                layer.setBorderColor(Some(&rgb(0x000000)));
            }
            view.addSubview(&badge);
        }

        let button_width = if row.open_label.is_some() { 34.0 } else { 0.0 };
        let wake_width = if row.wake.is_some() { 30.0 } else { 0.0 };
        // Says a click opens the row, and that it's open.
        let chevron_width = if row.expandable() { 18.0 } else { 0.0 };
        let text_w = w - 56.0 - 14.0 - button_width - wake_width - chevron_width;
        if row.expandable() {
            let chevron = self.label(
                if row.expanded { "⌄" } else { "›" },
                13.0,
                Weight::Semibold,
                p.done,
                rect(56.0 + text_w + 2.0, h - (ROW_HEAD + 17.0) / 2.0, 14.0, 17.0),
            );
            chevron.setAlignment(NSTextAlignment::Center);
            view.addSubview(&chevron);
        }
        self.name_line(&view, row, rect(56.0, h - 30.0, text_w, 17.0));
        // The status shares the title's line, flush right. It gets up to
        // half the line and is cut at its end; the title takes the rest.
        let line_y = h - 47.0;
        let status_w =
            (text_width(&row.status, &self.font(12.0, Weight::Regular)) + 6.0).min(text_w / 2.0);
        let status_x = 56.0 + text_w - status_w;
        let mark_x = status_x - 3.0 - DOT;
        view.addSubview(&self.label(
            &row.title,
            12.0,
            Weight::Regular,
            p.secondary,
            rect(56.0, line_y, mark_x - 12.0 - 56.0, 16.0),
        ));
        let color = match row.tone {
            Tone::Clay => p.waiting_text,
            Tone::Grey | Tone::Green => p.secondary,
        };
        view.addSubview(&self.mark_view(row.tone, rect(mark_x, line_y + 5.0, DOT, DOT)));
        view.addSubview(&self.label(
            &row.status,
            12.0,
            Weight::Regular,
            color,
            rect(status_x, line_y, status_w, 16.0),
        ));

        let mut bottom = 12.0;
        let cut = detail.as_ref().is_some_and(|detail| detail.too_long);
        if let Some(run) = row.run.as_ref().filter(|_| row.approval.is_none()) {
            let mut x = 56.0;
            let buttons: Vec<(&str, Sel, bool)> = if run.running {
                vec![("Stop", sel!(runStop:), false)]
            } else {
                vec![
                    ("Continue in Terminal", sel!(runTerminal:), true),
                    ("Open in VS Code", sel!(runVsCode:), false),
                    (
                        if run.branch.is_some() {
                            "Show the branch"
                        } else {
                            "Show the folder"
                        },
                        sel!(runReveal:),
                        false,
                    ),
                ]
            };
            for (title, action, filled) in buttons {
                let button_w = text_width(title, &self.font(13.0, Weight::Semibold)) + 28.0;
                let button = self.pill_button(
                    title,
                    action,
                    Some(if filled { p.allow } else { p.raised.into() }),
                    if filled { p.allow_text } else { p.primary },
                    rect(x, bottom, button_w, 30.0),
                );
                mark(&button, &row.id, None);
                view.addSubview(&button);
                x += button_w + 6.0;
            }
            bottom += 40.0;
        }
        if let (Some(approval), Some(ask)) = (&row.approval, &row.ask) {
            bottom = self.ask_bar(&view, row, ask, approval, w, bottom);
        }
        if let Some(approval) = row.approval.as_ref().filter(|_| row.ask.is_none()) {
            // Deny is safe whatever the command says; Allow only for what
            // you can read. Allow is the one filled thing in the row.
            let deny_x = if cut {
                view.addSubview(&self.label(
                    "Too long to show · allow in the editor",
                    12.0,
                    Weight::Regular,
                    p.secondary,
                    rect(122.0, bottom + 8.0, 240.0, 16.0),
                ));
                50.0
            } else {
                let allow = self.pill_button(
                    "Allow  ↩",
                    sel!(allow:),
                    Some(p.allow),
                    p.allow_text,
                    rect(56.0, bottom, 86.0, 32.0),
                );
                mark(&allow, &row.id, row.request);
                view.addSubview(&allow);
                let mut x = 146.0;
                if let Some(rule) = &row.always {
                    let title = format!("Always  {rule}");
                    let width = (text_width(&title, &self.font(13.0, Weight::Semibold)) + 28.0)
                        .min(ALWAYS_MAX_WIDTH);
                    let always = self.pill_button(
                        &title,
                        sel!(allowAlways:),
                        Some(p.raised.into()),
                        p.primary,
                        rect(x, bottom, width, 32.0),
                    );
                    always.setToolTip(Some(&NSString::from_str(
                        "Allow, and stop asking for this in the project",
                    )));
                    if let Some(cell) = always.cell() {
                        cell.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
                    }
                    mark(&always, &row.id, row.request);
                    view.addSubview(&always);
                    x += width + 4.0;
                }
                x
            };
            let deny = self.pill_button(
                "Deny",
                sel!(deny:),
                None,
                p.secondary,
                rect(deny_x, bottom, 64.0, 32.0),
            );
            mark(&deny, &row.id, row.request);
            view.addSubview(&deny);
            let left_w = text_width(&approval.left, &self.font(12.0, Weight::Regular)) + 6.0;
            let left_x = w - 14.0 - 22.0 - left_w;
            let left = self.label(
                &approval.left,
                12.0,
                Weight::Regular,
                p.secondary,
                rect(left_x, bottom + 8.0, left_w, 16.0),
            );
            left.setAlignment(NSTextAlignment::Right);
            view.addSubview(&left);
            // A cut command already says to answer it in the editor.
            let guard_x = deny_x + 64.0 + 12.0;
            // Beside Allow always there may be no room left for the lane.
            let room = left_x - 12.0 - guard_x;
            if let Some(guard) = row.guard.as_ref().filter(|_| !cut && room >= 60.0) {
                let label = self.label(
                    guard,
                    12.0,
                    Weight::Semibold,
                    if row.loses.is_some() {
                        p.waiting_text
                    } else {
                        p.secondary
                    },
                    rect(guard_x, bottom + 8.0, room, 16.0),
                );
                view.addSubview(&label);
            }
            view.addSubview(&self.countdown_ring(
                approval.fraction,
                approval.seconds,
                rect(w - 14.0 - 14.0, bottom + 9.0, 14.0, 14.0),
            ));
            bottom += 44.0;
        }
        if let Some(loses) = &row.loses {
            view.addSubview(&self.label(
                loses,
                12.0,
                Weight::Regular,
                p.waiting_text,
                rect(60.0, bottom, w - 60.0 - 14.0, 16.0),
            ));
            bottom += LOSES_LINE;
        }
        if let Some(covers) = &row.covers {
            view.addSubview(&self.label(
                covers,
                12.0,
                Weight::Regular,
                p.secondary,
                rect(60.0, bottom, w - 60.0 - 14.0, 16.0),
            ));
            bottom += LOSES_LINE;
        }
        if let Some(detail) = detail {
            let code_w = w - 56.0 - 14.0;
            let code = self.box_view(
                rect(56.0, bottom, code_w, detail.height + 9.0),
                p.inset,
                8.0_f64.min(p.row_radius),
            );
            code.addSubview(&detail.view);
            view.addSubview(&code);
        }
        let top = self.helper_lines(&view, row, w, h - ROW_HEAD);
        if row.expanded {
            let height = expansion_height(row);
            self.expansion(
                &view,
                row,
                rect(56.0, top - height + 4.0, w - 56.0 - 14.0, height - 4.0),
            );
        }
        if let Some(woken) = row.wake {
            let moon = self.symbol_button(
                if woken { "moon.fill" } else { "moon.zzz" },
                if woken {
                    "Stop waiting"
                } else {
                    "Wake me when done"
                },
                sel!(wakeMe:),
                if woken { p.primary } else { p.secondary },
                rect(
                    w - 14.0 - button_width - 28.0,
                    h - (ROW_HEAD + 26.0) / 2.0,
                    26.0,
                    26.0,
                ),
            );
            moon.setWantsLayer(true);
            if woken && let Some(layer) = moon.layer() {
                layer.setBackgroundColor(Some(&cg(p.raised)));
                layer.setCornerRadius(13.0);
            }
            let wake = crate::hotkey::display(&self.config.shortcuts.wake);
            moon.setToolTip(Some(&NSString::from_str(&if woken {
                "Stop waiting: everything arrives again".to_string()
            } else if wake.is_empty() {
                "Wake me when done: everything else waits until this finishes or needs you"
                    .to_string()
            } else {
                format!(
                    "Wake me when done: everything else waits until this finishes or needs you ({wake})"
                )
            })));
            mark(&moon, &row.id, None);
            view.addSubview(&moon);
        }
        // The whole row opens the session; this is the visible way in.
        if let Some(open) = row.open_label {
            let button = self.symbol_button(
                "arrow.up.forward",
                open,
                sel!(openSession:),
                p.primary,
                rect(w - 14.0 - 26.0, h - (ROW_HEAD + 26.0) / 2.0, 26.0, 26.0),
            );
            button.setWantsLayer(true);
            if let Some(layer) = button.layer() {
                layer.setBackgroundColor(Some(&cg(p.raised)));
                layer.setCornerRadius(13.0);
            }
            button.setToolTip(Some(&NSString::from_str(open)));
            mark(&button, &row.id, None);
            view.addSubview(&button);
        }
        view
    }

    /// Under the head: a line per helper while its chip is open, then what
    /// Guard allowed. Returns where the rest of the row starts.
    fn helper_lines(&self, view: &NSView, row: &RowView, w: CGFloat, mut top: CGFloat) -> CGFloat {
        let p = self.palette;
        if row.helpers_open {
            let bold = self.font(12.0, Weight::Semibold);
            let kind_w = row
                .helpers
                .iter()
                .map(|(kind, _, _)| text_width(kind, &bold) + 6.0)
                .fold(64.0, CGFloat::max)
                .min(150.0);
            let x = 56.0;
            let shown = row.helpers.iter().take(HELPER_LINES);
            for (i, (kind, call, age)) in shown.enumerate() {
                let line_y = top - (i + 1) as CGFloat * TRAIL_LINE + 2.0;
                view.addSubview(&self.mark_view(Tone::Green, rect(x, line_y + 4.5, DOT, DOT)));
                view.addSubview(&self.label(
                    kind,
                    12.0,
                    Weight::Semibold,
                    p.primary,
                    rect(x + DOT + 6.0, line_y, kind_w, 16.0),
                ));
                let call_x = x + DOT + 6.0 + kind_w + 4.0;
                view.addSubview(&self.label(
                    call,
                    12.0,
                    Weight::Regular,
                    p.secondary,
                    rect(call_x, line_y, w - 14.0 - 50.0 - call_x, 16.0),
                ));
                let age = self.label(
                    age,
                    12.0,
                    Weight::Regular,
                    p.done,
                    rect(w - 14.0 - 48.0, line_y, 48.0, 16.0),
                );
                age.setAlignment(NSTextAlignment::Right);
                view.addSubview(&age);
            }
            if row.helpers.len() > HELPER_LINES {
                let line_y = top - (HELPER_LINES + 1) as CGFloat * TRAIL_LINE + 2.0;
                view.addSubview(&self.label(
                    &format!("+{} more", row.helpers.len() - HELPER_LINES),
                    12.0,
                    Weight::Regular,
                    p.done,
                    rect(x + DOT + 6.0, line_y, 200.0, 16.0),
                ));
            }
            top -= helpers_height(row);
        }
        if let Some(trace) = &row.guarded {
            let label = self.label(
                trace,
                12.0,
                Weight::Regular,
                p.secondary,
                rect(56.0, top - LOSES_LINE + 2.0, w - 56.0 - 14.0, 16.0),
            );
            label.setToolTip(Some(&NSString::from_str(trace)));
            view.addSubview(&label);
            top -= LOSES_LINE;
        }
        top
    }

    /// A question's options, one button each, or a plan's three answers, in
    /// place of Allow and Deny; the time left stays at the bottom right.
    /// Returns the new bottom.
    fn ask_bar(
        &self,
        view: &NSView,
        row: &RowView,
        ask: &Ask,
        approval: &ApprovalView,
        w: CGFloat,
        mut bottom: CGFloat,
    ) -> CGFloat {
        let p = self.palette;
        let left_w = text_width(&approval.left, &self.font(12.0, Weight::Regular)) + 6.0;
        let left_x = w - 14.0 - 22.0 - left_w;
        let time_left = |y: CGFloat| {
            let left = self.label(
                &approval.left,
                12.0,
                Weight::Regular,
                p.secondary,
                rect(left_x, y + 8.0, left_w, 16.0),
            );
            left.setAlignment(NSTextAlignment::Right);
            view.addSubview(&left);
            view.addSubview(&self.countdown_ring(
                approval.fraction,
                approval.seconds,
                rect(w - 14.0 - 14.0, y + 9.0, 14.0, 14.0),
            ));
        };
        match ask {
            Ask::Questions(questions) => {
                let state = self.answering_of(&row.id, row.request, questions.len());
                let question = &questions[state.step];
                let picked = &state.picked[state.step];
                time_left(bottom - 4.0);
                let mut text_x = 60.0;
                if state.step > 0 {
                    let back = self.pill_button(
                        "Back",
                        sel!(questionBack:),
                        None,
                        p.secondary,
                        rect(52.0, bottom + 2.0, 52.0, 22.0),
                    );
                    mark(&back, &row.id, row.request);
                    view.addSubview(&back);
                    text_x = 108.0;
                }
                let mut text_right = left_x - 12.0;
                if question.multi || !picked.is_empty() {
                    let last = state.step + 1 == questions.len();
                    let title = if last { "Send  ↩" } else { "Next  ↩" };
                    let next_w = text_width(title, &self.font(12.0, Weight::Semibold)) + 24.0;
                    let ready = !picked.is_empty();
                    let next = self.pill_button(
                        title,
                        sel!(questionNext:),
                        Some(if ready { p.allow } else { p.raised.into() }),
                        if ready { p.allow_text } else { p.secondary },
                        rect(left_x - 10.0 - next_w, bottom + 2.0, next_w, 22.0),
                    );
                    next.setEnabled(ready);
                    mark(&next, &row.id, row.request);
                    view.addSubview(&next);
                    text_right = left_x - 18.0 - next_w;
                }
                let hint = match (questions.len(), question.multi) {
                    (1, false) => "Pick an answer, or answer in the editor".to_string(),
                    (1, true) => "Pick any, then send".to_string(),
                    (n, multi) => {
                        let mut hint = format!("{} of {n}", state.step + 1);
                        if !question.header.is_empty() {
                            hint += &format!(" · {}", question.header);
                        }
                        if multi {
                            hint += " · pick any";
                        }
                        hint
                    }
                };
                view.addSubview(&self.label(
                    &hint,
                    12.0,
                    Weight::Regular,
                    p.secondary,
                    rect(text_x, bottom + 4.0, (text_right - text_x).max(0.0), 16.0),
                ));
                bottom += QUESTION_FOOT;
                let font = self.font(12.5, Weight::Semibold);
                for (index, (label, description)) in question.options.iter().enumerate().rev() {
                    let chosen = picked.contains(&index);
                    // A left-aligned button title starts at its edge.
                    let lead = if chosen { " ✓ " } else { "   " };
                    let title = if description.is_empty() {
                        format!("{lead}{label}")
                    } else {
                        format!("{lead}{label}  ·  {description}")
                    };
                    let option = self.pill_button(
                        &title,
                        sel!(answerQuestion:),
                        Some(if chosen {
                            p.raised.into()
                        } else {
                            p.inset.into()
                        }),
                        p.primary,
                        rect(56.0, bottom, w - 56.0 - 14.0, OPTION_HEIGHT),
                    );
                    option.setFont(Some(&font));
                    option.setAlignment(NSTextAlignment::Left);
                    if let Some(layer) = option.layer() {
                        layer.setCornerRadius(10.0_f64.min(p.row_radius));
                    }
                    if let Some(cell) = option.cell() {
                        cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
                    }
                    option.setTag(index as isize);
                    mark(&option, &row.id, row.request);
                    view.addSubview(&option);
                    bottom += OPTION_HEIGHT + OPTION_GAP;
                }
                bottom + 4.0
            }
            Ask::Plan(_) => {
                let approve = self.pill_button(
                    "Approve  ↩",
                    sel!(allow:),
                    Some(p.allow),
                    p.allow_text,
                    rect(56.0, bottom, 104.0, 32.0),
                );
                mark(&approve, &row.id, row.request);
                view.addSubview(&approve);
                let edits_title = "Approve, accept edits";
                let edits_w = text_width(edits_title, &self.font(13.0, Weight::Semibold)) + 28.0;
                let edits = self.pill_button(
                    edits_title,
                    sel!(approveAcceptEdits:),
                    Some(p.raised.into()),
                    p.primary,
                    rect(164.0, bottom, edits_w, 32.0),
                );
                mark(&edits, &row.id, row.request);
                view.addSubview(&edits);
                let keep_x = 164.0 + edits_w + 4.0;
                let keep = self.pill_button(
                    "Keep planning",
                    sel!(keepPlanning:),
                    None,
                    p.secondary,
                    rect(keep_x, bottom, (left_x - 8.0 - keep_x).min(120.0), 32.0),
                );
                mark(&keep, &row.id, row.request);
                view.addSubview(&keep);
                time_left(bottom);
                bottom + 44.0
            }
        }
    }

    /// A finished session on one line: glyph, name, title, and the status
    /// flush right. The whole row opens it, so it has no arrow.
    fn compact_row(&self, view: &NSView, row: &RowView, w: CGFloat, h: CGFloat) {
        let p = self.palette;
        let text_y = (h - 17.0) / 2.0;
        view.addSubview(&self.image_view(
            self.claude_glyph.as_deref(),
            rect(14.0, (h - 22.0) / 2.0, 22.0, 22.0),
            6.0,
        ));
        let text_x = 46.0;
        let room = w - text_x - 14.0;
        let status_w =
            (text_width(&row.status, &self.font(12.0, Weight::Regular)) + 6.0).min(room / 2.0);
        let status_x = w - 14.0 - status_w;
        let mark_x = status_x - 3.0 - DOT;
        view.addSubview(&self.mark_view(row.tone, rect(mark_x, text_y + 5.0, DOT, DOT)));
        view.addSubview(&self.label(
            &row.status,
            12.0,
            Weight::Regular,
            p.secondary,
            rect(status_x, text_y, status_w, 16.0),
        ));
        let left_room = mark_x - 12.0 - text_x;
        let name_w = (text_width(&row.name, &self.font(13.0, Weight::Bold)) + 6.0).min(left_room);
        view.addSubview(&self.label(
            &row.name,
            13.0,
            Weight::Bold,
            p.primary,
            rect(text_x, text_y, name_w, 17.0),
        ));
        let title_x = text_x + name_w + 4.0;
        if left_room - name_w > 40.0 {
            view.addSubview(&self.label(
                &row.title,
                12.0,
                Weight::Regular,
                p.secondary,
                rect(title_x, text_y, mark_x - 12.0 - title_x, 16.0),
            ));
        }
    }

    /// The name, then the model, subagent and background chips. The panel
    /// never widens: the chips keep their size and the name is cut short,
    /// and if even they don't fit, they go from the right, the model last.
    fn name_line(&self, view: &NSView, row: &RowView, frame: CGRect) {
        let p = self.palette;
        let font = self.font(11.0, Weight::Semibold);
        // The model chip carries how full the context is, as a ring.
        let model_mark = row.context.as_ref().map_or(ChipMark::None, |(share, tip)| {
            ChipMark::Context(*share, tip)
        });
        let mut chips: Vec<(&str, ChipMark, CGFloat)> = row
            .model
            .iter()
            .map(|model| (model.as_str(), model_mark))
            .chain(
                row.plan
                    .iter()
                    .map(|plan| (plan.progress.as_str(), ChipMark::Progress(plan.fraction))),
            )
            .chain(
                row.subagents
                    .iter()
                    .map(|n| (n.as_str(), ChipMark::Working)),
            )
            .chain(
                row.background
                    .iter()
                    .map(|n| (n.as_str(), ChipMark::Working)),
            )
            .chain(
                row.run
                    .iter()
                    .filter_map(|run| run.branch.as_deref())
                    .map(|branch| (branch, ChipMark::None)),
            )
            .map(|(text, mark)| {
                let room = match mark {
                    ChipMark::None => 0.0,
                    ChipMark::Working => DOT + 5.0,
                    ChipMark::Context(..) => CONTEXT_RING + 5.0,
                    ChipMark::Progress(_) => PROGRESS_BAR + 5.0,
                };
                (text, mark, 7.0 + room + text_width(text, &font) + 7.0)
            })
            .collect();
        let room = |chips: &[(&str, ChipMark, CGFloat)]| {
            frame.size.width - chips.iter().map(|(_, _, w)| w + 6.0).sum::<CGFloat>()
        };
        while !chips.is_empty() && room(&chips) < 60.0 {
            chips.pop();
        }
        // A label pads its text by a few points each side.
        let name_w =
            (text_width(&row.name, &self.font(13.0, Weight::Bold)) + 6.0).min(room(&chips));
        view.addSubview(&self.label(
            &row.name,
            13.0,
            Weight::Bold,
            p.primary,
            rect(frame.origin.x, frame.origin.y, name_w, frame.size.height),
        ));
        let mut x = frame.origin.x + name_w + 4.0;
        let y = frame.origin.y + (frame.size.height - CHIP_HEIGHT) / 2.0;
        for (text, chip_mark, width) in chips {
            let chip = self.box_view(rect(x, y, width, CHIP_HEIGHT), p.inset, CHIP_HEIGHT / 2.0);
            let mark = chip_mark;
            let mut text_x = 7.0;
            match mark {
                ChipMark::None => {}
                ChipMark::Working => {
                    chip.addSubview(
                        &self
                            .mark_view(Tone::Green, rect(7.0, (CHIP_HEIGHT - DOT) / 2.0, DOT, DOT)),
                    );
                    text_x += DOT + 5.0;
                }
                ChipMark::Context(share, tip) => {
                    // Clay once it's close to compacting.
                    let color = if share >= CONTEXT_WARN {
                        p.waiting
                    } else {
                        p.secondary
                    };
                    let ring_y = (CHIP_HEIGHT - CONTEXT_RING) / 2.0;
                    chip.addSubview(&self.ring(
                        share,
                        0.0,
                        color,
                        rect(7.0, ring_y, CONTEXT_RING, CONTEXT_RING),
                    ));
                    chip.setToolTip(Some(&NSString::from_str(tip)));
                    text_x += CONTEXT_RING + 5.0;
                }
                ChipMark::Progress(fraction) => {
                    let bar_y = (CHIP_HEIGHT - 4.0) / 2.0;
                    chip.addSubview(&self.bar(
                        fraction,
                        p.working,
                        rect(8.0, bar_y, PROGRESS_BAR, 4.0),
                    ));
                    chip.setToolTip(Some(ns_string!("Steps of its to-do list done")));
                    text_x += PROGRESS_BAR + 5.0;
                }
            }
            chip.addSubview(&self.label(
                text,
                11.0,
                Weight::Semibold,
                p.secondary,
                rect(text_x - 3.0, 2.0, width - text_x + 1.0, 14.0),
            ));
            // The helpers chip opens a line per helper. Over its label, so
            // the click isn't the row's.
            if !row.helpers.is_empty() && row.subagents.as_deref() == Some(text) {
                let button =
                    self.new_button("", sel!(toggleHelpers:), rect(0.0, 0.0, width, CHIP_HEIGHT));
                button.setTransparent(true);
                button.setToolTip(Some(ns_string!("What each helper is on")));
                self::mark(&button, &row.id, None);
                chip.addSubview(&button);
            }
            view.addSubview(&chip);
            x += width + 6.0;
        }
    }

    /// A row's status mark: the clay dot waits, the turning ring works, a
    /// grey dot is done.
    fn mark_view(&self, tone: Tone, frame: CGRect) -> Retained<NSView> {
        let p = self.palette;
        let view = NSView::initWithFrame(NSView::alloc(self.mtm), frame);
        let root = CALayer::new();
        view.setLayer(Some(&root));
        view.setWantsLayer(true);
        let layer = CALayer::new();
        layer.setFrame(rect(0.0, 0.0, DOT, DOT));
        layer.setCornerRadius(DOT / 2.0);
        match tone {
            Tone::Clay => layer.setBackgroundColor(Some(&rgb(p.waiting))),
            Tone::Grey => layer.setBackgroundColor(Some(&rgb(p.done))),
            Tone::Green => {
                layer.setBorderWidth(1.5);
                layer.setBorderColor(Some(&cg(Fill {
                    rgb: p.working,
                    alpha: 0.28,
                })));
                let arc = arc_layer();
                arc.setStrokeColor(Some(&rgb(p.working)));
                if reduce_motion() {
                    arc.setStrokeEnd(1.0);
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
            content.addSubview(&self.label(
                "Nothing playing in Spotify",
                13.0,
                Weight::Regular,
                self.palette.secondary,
                rect(left + 4.0, y - 26.0, width - 120.0, 18.0),
            ));
            content.addSubview(&self.push_button(
                "Open Spotify",
                sel!(openSpotify:),
                rect(left + width - 112.0, y - 31.0, 112.0, 28.0),
            ));
            return y - 34.0;
        };
        let top = y;
        let art = music.art.as_deref().and_then(image);
        content.addSubview(&self.image_view(
            art.as_deref(),
            rect(left, top - 104.0, 104.0, 104.0),
            14.0,
        ));
        let x = left + 120.0;
        let w = width - 120.0;
        content.addSubview(&self.label(
            &music.name,
            16.0,
            Weight::Bold,
            self.palette.primary,
            rect(x, top - 22.0, w, 20.0),
        ));
        content.addSubview(&self.label(
            &music.byline,
            13.0,
            Weight::Regular,
            self.palette.secondary,
            rect(x, top - 41.0, w, 17.0),
        ));

        let track = NSView::initWithFrame(NSView::alloc(self.mtm), rect(x, top - 56.0, w, 4.0));
        let base = CALayer::new();
        base.setBackgroundColor(Some(&cg(self.palette.raised)));
        base.setCornerRadius(2.0);
        track.setLayer(Some(&base));
        track.setWantsLayer(true);
        let fill = CALayer::new();
        fill.setBackgroundColor(Some(&rgb(self.palette.primary)));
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
        content.addSubview(&track);

        let elapsed = self.label(
            &music.elapsed,
            11.0,
            Weight::Regular,
            self.palette.secondary,
            rect(x, top - 74.0, 60.0, 14.0),
        );
        content.addSubview(&elapsed);
        let total = self.label(
            &music.total,
            11.0,
            Weight::Regular,
            self.palette.secondary,
            rect(x + w - 60.0, top - 74.0, 60.0, 14.0),
        );
        total.setAlignment(NSTextAlignment::Right);
        content.addSubview(&total);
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

        let controls_y = top - 112.0;
        let (play, play_label) = if music.playing {
            ("pause.fill", "Pause")
        } else {
            ("play.fill", "Play")
        };
        content.addSubview(&self.symbol_button(
            "backward.fill",
            "Previous track",
            sel!(previousTrack:),
            self.palette.primary,
            rect(x - 6.0, controls_y, 36.0, 32.0),
        ));
        content.addSubview(&self.symbol_button(
            play,
            play_label,
            sel!(playPause:),
            self.palette.primary,
            rect(x + 32.0, controls_y, 36.0, 32.0),
        ));
        content.addSubview(&self.symbol_button(
            "forward.fill",
            "Next track",
            sel!(nextTrack:),
            self.palette.primary,
            rect(x + 70.0, controls_y, 36.0, 32.0),
        ));
        content.addSubview(&self.push_button(
            "Open Spotify",
            sel!(openSpotify:),
            rect(x + w - 112.0, controls_y + 2.0, 112.0, 28.0),
        ));
        controls_y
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
        content.addSubview(&self.label(
            "Settings",
            13.0,
            Weight::Bold,
            self.palette.primary,
            rect(left + 4.0, y + 5.0, 100.0, 18.0),
        ));
        content.addSubview(&self.segmented(
            &["General", "Guard", "Commands"],
            self.settings_page,
            sel!(pickSettingsPage:),
            rect(left + (width - 270.0) / 2.0, y + 1.0, 270.0, 26.0),
        ));
        content.addSubview(&self.pill_button(
            "Done",
            sel!(doneSettings:),
            Some(self.palette.raised.into()),
            self.palette.primary,
            rect(left + width - 64.0, y, 64.0, 28.0),
        ));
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
        let lanes = self.box_view(rect(left, y, width, lanes_height), p.row, 16.0);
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
                    p.inset,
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
                "Say what Allow let through",
                "A quiet line per row for this turn: Looks: git status, ls ×2",
            )],
            width,
        );
        y -= trace.frame().size.height;
        trace.setFrameOrigin(CGPoint::new(left, y));
        content.addSubview(&trace);

        for line in [
            "Allow answers at once, with no drop-down. Touch ID is asked for Allow, not Deny.",
            "Anything Guard can't read, such as $(…), sh -c or an MCP tool, always asks.",
            "Claude Code's own allow and deny rules come first: only what it asks reaches here.",
        ] {
            y -= 22.0;
            content.addSubview(&self.label(
                line,
                11.0,
                Weight::Regular,
                p.secondary,
                rect(left + 4.0, y, width - 8.0, 14.0),
            ));
        }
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

        y -= 28.0;
        content.addSubview(&self.section("Slow commands", rect(left + 4.0, y, width, 14.0)));
        y -= 8.0;
        let switches = self.switch_group(
            &[
                (
                    Switch::SlowCommands,
                    "Tell me when a slow command ends",
                    "Only while its terminal isn't in front; a click brings its tab back",
                ),
                (
                    Switch::PassSound,
                    "A sound when one passes",
                    "A failure always sounds",
                ),
            ],
            width,
        );
        y -= switches.frame().size.height;
        switches.setFrameOrigin(CGPoint::new(left, y));
        content.addSubview(&switches);

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("When it ran at least", rect(left + 4.0, y, width, 14.0)));
        y -= 8.0 + 26.0;
        let after = config::SLOW_AFTER
            .iter()
            .position(|secs| *secs == self.config.commands.after_secs);
        let control = self.segmented(
            &["30 s", "1 min", "5 min"],
            after.unwrap_or(0),
            sel!(pickSlowAfter:),
            rect(left, y, 240.0, 26.0),
        );
        // Another value set in the file: none of these is it.
        if after.is_none() {
            control.setSelectedSegment(-1);
        }
        content.addSubview(&control);

        y -= 18.0 + 14.0;
        content.addSubview(
            &self.section("Never for these programs", rect(left + 4.0, y, width, 14.0)),
        );
        y -= 8.0 + 34.0;
        content.addSubview(&self.box_view(
            rect(left, y, width, 34.0),
            p.inset,
            10.0_f64.min(p.row_radius),
        ));
        let field = NSTextField::initWithFrame(
            NSTextField::alloc(self.mtm),
            rect(left + 10.0, y + 8.0, width - 20.0, 18.0),
        );
        field.setEditable(true);
        field.setSelectable(true);
        field.setBezeled(false);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&self.font(13.0, Weight::Regular)));
        field.setTextColor(Some(&ns_color(p.primary)));
        field.setStringValue(&NSString::from_str(&self.config.commands.ignore.join(", ")));
        if let Some(cell) = field.cell() {
            cell.setScrollable(true);
            cell.setSendsActionOnEndEditing(true);
        }
        let target: &AnyObject = &self.actions;
        unsafe { field.setTarget(Some(target)) };
        unsafe { field.setAction(Some(sel!(editIgnore:))) };
        content.addSubview(&field);
        y -= 20.0;
        content.addSubview(&self.label(
            "Programs you live in, such as an editor or ssh, run as long as you use them.",
            11.0,
            Weight::Regular,
            p.secondary,
            rect(left + 4.0, y, width - 8.0, 14.0),
        ));

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Your shell", rect(left + 4.0, y, width, 14.0)));
        let (status, detail) = if shell_hooked() {
            (
                "zsh reports to Peal",
                "Added to ~/.zshrc by peal install-shell; peal uninstall-shell takes it out",
            )
        } else {
            (
                "Not set up yet",
                "Run peal install-shell in a terminal, then open a new window",
            )
        };
        y -= 8.0 + 46.0;
        let shell = self.box_view(rect(left, y, width, 46.0), p.row, 16.0);
        shell.addSubview(&self.label(
            status,
            13.0,
            Weight::Regular,
            p.primary,
            rect(14.0, 23.0, width - 28.0, 17.0),
        ));
        shell.addSubview(&self.label(
            detail,
            11.0,
            Weight::Regular,
            p.secondary,
            rect(14.0, 8.0, width - 28.0, 14.0),
        ));
        content.addSubview(&shell);
        y -= 12.0;
        (content, CANVAS_HEIGHT - y + 14.0)
    }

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
        let tile_height = 88.0;
        y -= 8.0 + tile_height;
        let tile_width = (width - 20.0) / 3.0;
        let music = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("music.note"),
            None,
        );
        let tiles = [
            (Switch::Spotify, "Spotify", "Art, meter and player", music),
            (
                Switch::Claude,
                "Claude Code",
                "Terminal and VS Code",
                self.claude_glyph.clone(),
            ),
            (
                Switch::Scripts,
                "Other scripts",
                "Anything run by peal notify",
                self.default_glyph.clone(),
            ),
        ];
        for (i, (switch, name, detail, glyph)) in tiles.into_iter().enumerate() {
            let x = left + i as CGFloat * (tile_width + 10.0);
            let tile = self.box_view(rect(x, y, tile_width, tile_height), self.palette.row, 16.0);
            let icon = self.image_view(
                glyph.as_deref(),
                rect(12.0, tile_height - 12.0 - 32.0, 32.0, 32.0),
                8.0,
            );
            icon.setContentTintColor(Some(&ns_color(self.palette.primary)));
            tile.addSubview(&icon);
            tile.addSubview(&self.switch(
                switch,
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
            if !switch.get(config) {
                tile.setAlphaValue(0.5);
            }
            content.addSubview(&tile);
        }

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Look", rect(left + 4.0, y, column, 14.0)));
        content.addSubview(&self.section("Allow button", rect(right + 4.0, y, column, 14.0)));
        y -= 8.0;
        content.addSubview(&self.theme_popup(rect(left, y - 24.0, column, 24.0)));
        let accent = ACCENTS.iter().position(|a| *a == config.look.accent);
        content.addSubview(&self.segmented(
            &["Theme colour", "System accent"],
            accent.unwrap_or(0),
            sel!(pickAccent:),
            rect(right, y - 26.0, column, 26.0),
        ));
        y -= 26.0;

        y -= 18.0 + 14.0;
        content.addSubview(&self.section("Opens when you", rect(left + 4.0, y, column, 14.0)));
        content.addSubview(&self.section("Claude Code", rect(right + 4.0, y, column, 14.0)));
        y -= 8.0;
        let open_on = OPEN_ON.iter().position(|o| *o == config.notch.open_on);
        content.addSubview(&self.segmented(
            &["Hover", "Click", "Shortcut"],
            open_on.unwrap_or(0),
            sel!(pickOpenOn:),
            rect(left, y - 26.0, column, 26.0),
        ));
        let shortcut = crate::hotkey::display(&config.shortcuts.open);
        let reach = if shortcut.is_empty() {
            "No shortcut set in config.json".to_string()
        } else {
            format!("{shortcut} opens it from anywhere")
        };
        content.addSubview(&self.label(
            &reach,
            11.0,
            Weight::Regular,
            self.palette.secondary,
            rect(left + 4.0, y - 26.0 - 22.0, column - 8.0, 14.0),
        ));
        let claude_rows = [
            (
                Switch::ApproveFromNotch,
                "Allow and Deny here",
                "The editor's prompt stays up too",
            ),
            (
                Switch::QuietWhenInFront,
                "Stay quiet when it's in front",
                "Its app is already the front app",
            ),
            (
                Switch::OnlyWhenNeeded,
                "Only when it needs me",
                "No drop-down for Finished",
            ),
            (
                Switch::Subagents,
                "Subagents finishing",
                "A soft sound and a ripple",
            ),
        ];
        let group = self.switch_group(&claude_rows, column);
        let group_height = group.frame().size.height;
        group.setFrameOrigin(CGPoint::new(right, y - group_height));
        content.addSubview(&group);

        // From here each column stacks on its own, so the taller Claude
        // Code group leaves no hole under the shortcut hint.
        let mut left_y = y - 26.0 - 22.0 - 18.0 - 14.0;
        let mut right_y = y - group_height - 18.0 - 14.0;
        content.addSubview(&self.section("Sounds", rect(left + 4.0, left_y, column, 14.0)));
        content.addSubview(&self.section(
            "Screens without a notch",
            rect(right + 4.0, right_y, column, 14.0),
        ));
        left_y -= 8.0;
        right_y -= 8.0;
        let row_height = 36.0;
        let sounds_height = row_height * SOUND_KINDS.len() as CGFloat;
        let sounds = self.box_view(
            rect(left, left_y - sounds_height, column, sounds_height),
            self.palette.row,
            16.0,
        );
        for (i, kind) in SOUND_KINDS.into_iter().enumerate() {
            let row_y = sounds_height - (i + 1) as CGFloat * row_height;
            let dot = match kind {
                Kind::Approval => self.palette.waiting,
                Kind::Question => QUESTION,
                Kind::Waiting => self.palette.waiting_text,
                Kind::Finished => self.palette.working,
                Kind::Subagent => self.palette.done,
            };
            sounds.addSubview(&self.box_view(rect(14.0, row_y + 14.0, 8.0, 8.0), dot, 4.0));
            sounds.addSubview(&self.label(
                kind_name(kind),
                13.0,
                Weight::Regular,
                self.palette.primary,
                rect(30.0, row_y + 9.0, 80.0, 17.0),
            ));
            sounds.addSubview(&self.sound_popup(
                kind,
                i,
                rect(column - 14.0 - 28.0 - 116.0, row_y + 7.0, 116.0, 22.0),
            ));
            let preview = self.symbol_button(
                "play.fill",
                "Preview",
                sel!(previewSound:),
                self.palette.secondary,
                rect(column - 14.0 - 28.0, row_y + 4.0, 28.0, 28.0),
            );
            preview.setTag(i as isize);
            sounds.addSubview(&preview);
        }
        content.addSubview(&sounds);

        let no_notch = NO_NOTCH.iter().position(|n| *n == config.notch.no_notch);
        content.addSubview(&self.segmented(
            &["Pill at the top", "Banners only"],
            no_notch.unwrap_or(0),
            sel!(pickNoNotch:),
            rect(right, right_y - 26.0, column, 26.0),
        ));
        let focus = self.switch_group(
            &[(
                Switch::FollowFocus,
                "Follow Focus modes",
                "Focus can silence arrivals",
            )],
            column,
        );
        right_y -= 26.0 + 10.0 + focus.frame().size.height;
        focus.setFrameOrigin(CGPoint::new(right, right_y));
        content.addSubview(&focus);
        left_y -= sounds_height;
        left_y -= 18.0 + 14.0;
        content.addSubview(&self.section("Usage left", rect(left + 4.0, left_y, column, 14.0)));
        left_y -= 8.0;
        let usage = self.switch_group(
            &[
                (
                    Switch::SessionWarning,
                    "Near the session limit",
                    "One arrival at 90%",
                ),
                (
                    Switch::WeekWarning,
                    "Near the week limit",
                    "At 75%, 90%, and a fast pace",
                ),
            ],
            column,
        );
        left_y -= usage.frame().size.height;
        usage.setFrameOrigin(CGPoint::new(left, left_y));
        content.addSubview(&usage);
        y = left_y.min(right_y);

        y -= 16.0 + 20.0;
        content.addSubview(&self.label(
            "Saved as you go to ~/.config/peal/config.json",
            11.0,
            Weight::Regular,
            self.palette.secondary,
            rect(left + 4.0, y + 4.0, width - 220.0, 14.0),
        ));
        content.addSubview(&self.pill_button(
            "Reveal in Finder",
            sel!(revealConfig:),
            None,
            self.palette.secondary,
            rect(left + width - 208.0, y, 128.0, 22.0),
        ));
        content.addSubview(&self.pill_button(
            "Quit Peal",
            sel!(quit:),
            Some(self.palette.raised.into()),
            self.palette.primary,
            rect(left + width - 76.0, y, 76.0, 22.0),
        ));

        y -= 10.0 + 22.0;
        let current = env!("CARGO_PKG_VERSION");
        let status = match &self.update {
            Some((version, false)) => match &self.update_failed {
                Some(reason) => format!("Couldn't install Peal {version}: {reason}"),
                None => format!("Peal {version} is out. You have {current}."),
            },
            Some((version, true)) => format!("Installing Peal {version}…"),
            None => format!("Peal {current}"),
        };
        content.addSubview(&self.label(
            &status,
            11.0,
            Weight::Regular,
            self.palette.secondary,
            rect(left + 4.0, y + 4.0, width - 220.0, 14.0),
        ));
        if let Some((_, installing)) = &self.update {
            content.addSubview(&self.pill_button(
                "What's new",
                sel!(releaseNotes:),
                None,
                self.palette.secondary,
                rect(left + width - 184.0, y, 104.0, 22.0),
            ));
            let update = self.pill_button(
                "Update",
                sel!(update:),
                Some(self.palette.allow),
                self.palette.allow_text,
                rect(left + width - 76.0, y, 76.0, 22.0),
            );
            update.setEnabled(!installing);
            content.addSubview(&update);
        }
        (content, CANVAS_HEIGHT - y + 14.0)
    }

    fn section(&self, title: &str, frame: CGRect) -> Retained<NSTextField> {
        self.label(
            &title.to_uppercase(),
            11.0,
            Weight::Bold,
            self.palette.done,
            frame,
        )
    }

    /// Rows of title, detail and a switch in one rounded box.
    fn switch_group(&self, rows: &[(Switch, &str, &str)], width: CGFloat) -> Retained<NSView> {
        let row_height = 46.0;
        let height = row_height * rows.len() as CGFloat;
        let group = self.box_view(rect(0.0, 0.0, width, height), self.palette.row, 16.0);
        let text_width = width - 14.0 - 38.0 - 22.0;
        for (i, (switch, title, detail)) in rows.iter().enumerate() {
            let row_y = height - (i + 1) as CGFloat * row_height;
            if i > 0 {
                group.addSubview(&self.box_view(
                    rect(14.0, row_y + row_height, width - 14.0, 1.0),
                    self.palette.inset,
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
            group.addSubview(
                &self.switch(*switch, rect(width - 14.0 - 38.0, row_y + 12.0, 38.0, 22.0)),
            );
        }
        group
    }

    fn switch(&self, switch: Switch, frame: CGRect) -> Retained<NSSwitch> {
        let control = NSSwitch::initWithFrame(NSSwitch::alloc(self.mtm), frame);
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
        control
    }

    fn sound_popup(&self, kind: Kind, tag: usize, frame: CGRect) -> Retained<NSPopUpButton> {
        let popup =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(self.mtm), frame, false);
        let titles: Vec<_> = sound_choices().map(NSString::from_str).collect();
        popup.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
        let current = self.config.sounds.name(kind);
        let chosen = if sound_choices().any(|s| s == current) {
            current
        } else {
            kind.sound()
        };
        popup.selectItemWithTitle(&NSString::from_str(chosen));
        popup.setControlSize(NSControlSize::Small);
        popup.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        popup.setTag(tag as isize);
        self.target(&popup, sel!(pickSound:));
        popup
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

    /// A row's box. With a session, clicking it opens that session.
    fn row_box(&self, frame: CGRect, session: Option<&str>) -> Retained<NSView> {
        let Some(session) = session else {
            return self.box_view(frame, self.palette.row, self.palette.row_radius);
        };
        let view: Retained<PealRowView> =
            unsafe { msg_send![PealRowView::alloc(self.mtm), initWithFrame: frame] };
        let _: () = unsafe { msg_send![&*view, setIdentifier: &*NSString::from_str(session)] };
        self.fill_view(&view, self.palette.row, self.palette.row_radius);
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

    fn scale(&self) -> CGFloat {
        self.panel.backingScaleFactor()
    }

    fn new_button(&self, title: &str, action: Sel, frame: CGRect) -> Retained<PealButton> {
        let button = button(self.mtm, &self.actions, action, frame);
        button.setTitle(&NSString::from_str(title));
        button
    }

    fn push_button(&self, title: &str, action: Sel, frame: CGRect) -> Retained<PealButton> {
        let button = self.new_button(title, action, frame);
        button.setBezelStyle(NSBezelStyle::Push);
        button.setControlSize(NSControlSize::Small);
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
        if let (Some(layer), Some(paint)) = (button.layer(), background) {
            let color = match paint {
                Paint::Fill(fill) => cg(fill),
                Paint::SystemAccent => accent_color(),
            };
            layer.setBackgroundColor(Some(&color));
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
        } else if usage.session >= crate::usage::HOT {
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
        const HEIGHT: CGFloat = 132.0;
        const DIAL: CGFloat = 84.0;
        let p = self.palette;
        let top = y - 4.0;
        let strip = self.box_view(rect(left, top - HEIGHT, width, HEIGHT), p.row, p.row_radius);
        strip.addSubview(&self.dial(
            usage,
            8.0,
            5.0,
            true,
            rect(12.0, HEIGHT - 12.0 - DIAL, DIAL, DIAL),
        ));
        let (ring, hand) = self.dial_colors(usage);
        let grey = |color: u32| if usage.stale { p.done } else { color };
        let column_x = 12.0 + DIAL + 18.0;
        let column_w = (width - column_x - 12.0 - 16.0) / 2.0;
        let columns = [
            (
                "This session · the ring",
                &usage.session_pct,
                usage.session,
                &usage.session_reset,
                ring,
                if usage.session >= crate::usage::HOT && !usage.session_over {
                    p.waiting_text
                } else {
                    grey(p.primary)
                },
            ),
            (
                "This week · the hand",
                &usage.week_pct,
                usage.week,
                &usage.week_reset,
                hand,
                hand,
            ),
        ];
        let big = self.font(20.0, Weight::Semibold);
        let small = self.font(11.5, Weight::Regular);
        for (i, (heading, pct, share, reset, color, text)) in columns.into_iter().enumerate() {
            // "· in 3 days" goes first when the line is too long: the day
            // already says when.
            let reset = match reset.split_once(" · in ") {
                Some((when, _)) if text_width(reset, &small) > column_w + 4.0 => when,
                _ => reset.as_str(),
            };
            let x = column_x + i as CGFloat * (column_w + 16.0);
            strip.addSubview(&self.box_view(rect(x, HEIGHT - 26.0 + 3.0, 8.0, 8.0), color, 4.0));
            strip.addSubview(&self.heading(
                heading,
                rect(x + 12.0, HEIGHT - 26.0, column_w - 12.0, 14.0),
            ));
            let pct_w = text_width(pct, &big) + 6.0;
            let number = self.label(
                pct,
                20.0,
                Weight::Semibold,
                text,
                rect(x - 2.0, HEIGHT - 60.0, pct_w, 26.0),
            );
            strip.addSubview(&number);
            strip.addSubview(&self.label(
                "used",
                11.5,
                Weight::Regular,
                p.secondary,
                rect(x + pct_w, HEIGHT - 57.0, 40.0, 15.0),
            ));
            strip.addSubview(&self.bar(share, color, rect(x, HEIGHT - 72.0, column_w, 6.0)));
            strip.addSubview(&self.label(
                reset,
                11.5,
                Weight::Regular,
                p.secondary,
                rect(x - 2.0, HEIGHT - 94.0, column_w + 4.0, 15.0),
            ));
        }
        strip.addSubview(&self.label(
            &usage.freshness,
            11.0,
            Weight::Regular,
            p.done,
            rect(column_x - 2.0, 12.0, width - column_x - 10.0, 14.0),
        ));
        content.addSubview(&strip);
        top - HEIGHT - 10.0
    }

    /// One Allow for the sessions waiting on the same call: what it is,
    /// whose they are, and the button. `frame`'s top is where it hangs from.
    fn alike_strip(&self, alike: &AlikeView, frame: CGRect) -> Retained<NSView> {
        const HEIGHT: CGFloat = 120.0;
        let p = self.palette;
        let w = frame.size.width;
        let strip = self.box_view(
            rect(frame.origin.x, frame.origin.y - HEIGHT, w, HEIGHT),
            p.row,
            p.row_radius,
        );
        strip.addSubview(&self.heading(&alike.heading, rect(14.0, HEIGHT - 26.0, w - 28.0, 14.0)));
        // One line of it: each row below shows the whole of what it allows.
        let first = alike.detail.lines().next().unwrap_or_default();
        let shown = if first.len() < alike.detail.len() {
            format!("{first} …")
        } else {
            first.to_string()
        };
        let detail = self.label(
            &shown,
            12.0,
            Weight::Regular,
            p.code,
            rect(12.0, HEIGHT - 48.0, w - 24.0, 17.0),
        );
        detail.setAttributedStringValue(&self.command(&shown));
        detail.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        strip.addSubview(&detail);
        strip.addSubview(&self.label(
            &alike.whose,
            11.5,
            Weight::Regular,
            p.secondary,
            rect(12.0, HEIGHT - 68.0, w - 24.0, 15.0),
        ));
        let button = self.pill_button(
            &alike.button,
            sel!(allowAll:),
            Some(p.allow),
            p.allow_text,
            rect(12.0, 12.0, w - 24.0, 32.0),
        );
        button.setToolTip(Some(ns_string!(
            "Allow each once: no rule is saved, and nothing else is let through"
        )));
        let members: Vec<String> = alike
            .members
            .iter()
            .map(|(session, request)| format!("{session}\u{1f}{request}"))
            .collect();
        let _: () = unsafe {
            msg_send![&*button, setIdentifier: &*NSString::from_str(&members.join("\u{1e}"))]
        };
        strip.addSubview(&button);
        strip
    }

    /// An opened row: its plan, with the step being done bright, beside
    /// its last steps, newest first.
    fn expansion(&self, view: &NSView, row: &RowView, frame: CGRect) {
        let p = self.palette;
        let top = frame.origin.y + frame.size.height;
        let plan = row.plan.as_ref();
        let column_w = if plan.is_some() {
            (frame.size.width - 18.0) / 2.0
        } else {
            frame.size.width
        };
        let mut x = frame.origin.x;
        if let Some(plan) = plan {
            view.addSubview(&self.heading("Plan", rect(x, top - 14.0, column_w, 14.0)));
            for (i, (step, state)) in plan_window(&plan.steps).iter().enumerate() {
                let line_y = top - 14.0 - 6.0 - (i + 1) as CGFloat * TRAIL_LINE + 2.0;
                let dot = rect(x, line_y + 2.0, 12.0, 12.0);
                match state {
                    TodoState::Done => view.addSubview(&self.box_view(dot, p.working, 6.0)),
                    TodoState::Doing => view.addSubview(&self.ring(0.75, 0.0, p.working, dot)),
                    TodoState::Pending => view.addSubview(&self.ring(0.0, 0.0, p.done, dot)),
                }
                view.addSubview(&self.label(
                    step,
                    12.0,
                    Weight::Regular,
                    if *state == TodoState::Doing {
                        p.primary
                    } else {
                        p.secondary
                    },
                    rect(x + 18.0, line_y, column_w - 18.0, 16.0),
                ));
            }
            x += column_w + 18.0;
        }
        view.addSubview(&self.heading("Last steps", rect(x, top - 14.0, column_w, 14.0)));
        let bold = self.font(12.0, Weight::Semibold);
        let tool_w = row
            .trail
            .iter()
            .map(|(_, tool, _)| text_width(tool, &bold) + 4.0)
            .fold(64.0, CGFloat::max)
            .min(column_w / 2.0);
        for (i, (age, tool, argument)) in row.trail.iter().enumerate() {
            let line_y = top - 14.0 - 6.0 - (i + 1) as CGFloat * TRAIL_LINE + 2.0;
            view.addSubview(&self.label(
                age,
                12.0,
                Weight::Regular,
                p.done,
                rect(x - 2.0, line_y, 44.0, 16.0),
            ));
            view.addSubview(&self.label(
                tool,
                12.0,
                Weight::Semibold,
                p.primary,
                rect(x + 42.0, line_y, tool_w, 16.0),
            ));
            view.addSubview(&self.label(
                argument,
                12.0,
                Weight::Regular,
                p.secondary,
                rect(x + 44.0 + tool_w, line_y, column_w - 44.0 - tool_w, 16.0),
            ));
        }
        if row.trail.is_empty() {
            view.addSubview(&self.label(
                "Nothing yet",
                12.0,
                Weight::Regular,
                p.done,
                rect(x - 2.0, top - 14.0 - 6.0 - TRAIL_LINE + 2.0, column_w, 16.0),
            ));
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
    button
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
        "Pin to Shelf"
    };
    for (title, action, enabled) in [
        (Some(pin), sel!(pinItem:), flags.contains('t')),
        (Some("Copy"), sel!(copyItem:), true),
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

/// The parts of the panel that need new views when they change; the progress
/// and elapsed time move on their own.
fn structure(view: &PanelView) -> PanelView {
    let mut view = view.clone();
    for approval in view.rows.iter_mut().filter_map(|row| row.approval.as_mut()) {
        approval.fraction = 0.0;
        approval.seconds = 0.0;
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
    if !old.expanded && !new.expanded {
        head_swapped.trail.clone_from(&old.trail);
    }
    head_swapped == *old
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Approval => "Approval",
        Kind::Question => "Question",
        Kind::Waiting => "Waiting",
        Kind::Finished => "Finished",
        Kind::Subagent => "Subagent",
    }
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
pub fn picture(
    banner: &Banner,
    claude: &Option<Retained<NSImage>>,
    default: &Option<Retained<NSImage>>,
) -> Option<Retained<NSImage>> {
    match &banner.image {
        Some(Image::File(path)) => image(path),
        Some(Image::Glyph(Glyph::Claude)) => claude.clone(),
        Some(Image::Glyph(Glyph::Default)) | None => default.clone(),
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

fn symbol_exists(name: &str) -> bool {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
        .is_some()
}

/// A question's option buttons, and the line under them.
const OPTION_HEIGHT: CGFloat = 30.0;
const OPTION_GAP: CGFloat = 4.0;
const QUESTION_FOOT: CGFloat = 28.0;

/// How tall a row's answering part is: Allow and Deny, a plan's three
/// answers, or one button per option of the question on screen.
fn approval_height(row: &RowView, step: usize) -> CGFloat {
    match (&row.approval, &row.ask) {
        (None, _) => 0.0,
        (Some(_), Some(Ask::Questions(questions))) => {
            let options = questions
                .get(step)
                .or(questions.last())
                .map_or(0, |question| question.options.len());
            QUESTION_FOOT + (OPTION_HEIGHT + OPTION_GAP) * options as CGFloat + 4.0
        }
        (Some(_), _) => 44.0,
    }
}

/// A dispatched session's buttons, when it isn't waiting on you.
fn run_bar_height(row: &RowView) -> CGFloat {
    if row.run.is_some() && row.approval.is_none() {
        40.0
    } else {
        0.0
    }
}

/// What a chip shows before its text.
#[derive(Clone, Copy)]
enum ChipMark<'a> {
    None,
    /// The turning ring of something working.
    Working,
    /// How full the context is, and its tooltip.
    Context(f64, &'a str),
    /// How far through its to-do list.
    Progress(f64),
}

/// The short bar in the plan's chip.
const PROGRESS_BAR: CGFloat = 16.0;
/// The plan steps an opened row lists; past them, the window follows the
/// step being done.
const PLAN_LINES: usize = 7;
const TRAIL_LINE: CGFloat = 20.0;

/// The opened part of a row: its plan beside its trail, a heading and a
/// line per step.
/// The most helpers listed by name; the rest are counted.
const HELPER_LINES: usize = 5;

fn helpers_height(row: &RowView) -> CGFloat {
    if !row.helpers_open {
        return 0.0;
    }
    let lines = row.helpers.len().min(HELPER_LINES) + usize::from(row.helpers.len() > HELPER_LINES);
    lines as CGFloat * TRAIL_LINE + 4.0
}

/// What the row adds under its head: helpers and the Guard trace.
fn head_extra(row: &RowView) -> CGFloat {
    if row.compact {
        return 0.0;
    }
    helpers_height(row)
        + if row.guarded.is_some() {
            LOSES_LINE
        } else {
            0.0
        }
}

fn expansion_height(row: &RowView) -> CGFloat {
    if !row.expanded {
        return 0.0;
    }
    let plan = row
        .plan
        .as_ref()
        .map_or(0, |plan| plan.steps.len().min(PLAN_LINES));
    let lines = plan.max(row.trail.len()).max(1);
    8.0 + 14.0 + 6.0 + lines as CGFloat * TRAIL_LINE + 4.0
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
    let start = doing.saturating_sub(2).min(steps.len() - PLAN_LINES);
    &steps[start..start + PLAN_LINES]
}

/// The context ring in the model chip.
const CONTEXT_RING: CGFloat = 9.0;
/// Past this share, the ring turns clay: the session is near compacting.
const CONTEXT_WARN: f64 = 0.8;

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
        }
    }
}

/// The prompts most worth a click, offered under the field.
const PRESETS: [&str; 3] = [
    "Run the tests and fix what fails",
    "Review my uncommitted changes",
    "Write the commit message",
];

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

/// The program a shell command runs, as a UTF-16 range of the detail
/// ("Bash: npm run build" → "npm").
fn program(detail: &str) -> Option<NSRange> {
    let command = detail.strip_prefix("Bash: ")?;
    let start = "Bash: ".encode_utf16().count();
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
    let accent = NSColor::controlAccentColor();
    let color: *mut CGColor = unsafe { msg_send![&*accent, CGColor] };
    match std::ptr::NonNull::new(color) {
        // SAFETY: NSColor returns a valid CGColor it owns; retaining it
        // keeps it alive past the NSColor.
        Some(color) => unsafe { CFRetained::retain(color) },
        None => rgb(0x0A84FF),
    }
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
    fn a_finished_session_drops_down_briefly_and_anything_else_stays_longer() {
        assert_eq!(
            arrival_time(Origin::Claude(Kind::Finished)),
            Duration::from_secs(2)
        );
        assert_eq!(
            arrival_time(Origin::Claude(Kind::Approval)),
            Duration::from_secs(4)
        );
        assert_eq!(arrival_time(Origin::Spotify), Duration::from_secs(4));
    }

    #[test]
    fn the_program_of_a_shell_command_is_found_in_utf16() {
        let range = program("Bash: npm run build").unwrap();
        assert_eq!((range.location, range.length), (6, 3));
        let range = program("Bash:   é-tool --x").unwrap();
        assert_eq!((range.location, range.length), (8, 6));
        assert!(program("Edit: ~/src/main.rs").is_none());
        assert!(program("Bash: ").is_none());
    }
}
