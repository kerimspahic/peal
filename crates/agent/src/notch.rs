//! The black shape around the MacBook notch, drawn with Core Animation in a
//! borderless panel that sits above the menu bar on every Space.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSFont, NSFontWeightSemibold, NSImage, NSMainMenuWindowLevel,
    NSPanel, NSScreen, NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::{CFRetained, CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGMutablePath, CGPath};
use objc2_foundation::{NSNumber, NSString, ns_string};
use objc2_quartz_core::{
    CABasicAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CAShapeLayer,
    CASpringAnimation, CATextLayer, CATransaction, kCAAlignmentLeft, kCAGravityResizeAspectFill,
    kCAMediaTimingFunctionEaseInEaseOut,
};

use crate::store::{Left, NotchModel, Right};

/// The concave flare where the shape meets the menu bar.
const EAR: CGFloat = 6.0;
/// Each wing. Much wider and the wings start covering app menus.
const WING: CGFloat = 74.0;
const BOTTOM_RADIUS: CGFloat = 10.0;
const ICON: CGFloat = 20.0;
const DOT: CGFloat = 7.0;
/// 11 pt keeps "2 waiting" inside the wing; 12 pt needs about 85 pt.
const LABEL_SIZE: CGFloat = 11.0;
const BAR_WIDTH: CGFloat = 3.0;
const BAR_GAP: CGFloat = 2.5;
const BAR_HEIGHT: CGFloat = 13.0;
/// Close to SwiftUI's default spring (response 0.4 s, damping 0.8):
/// stiffness = (2π / response)², damping = 4π · ratio / response.
const STIFFNESS: CGFloat = 247.0;
const DAMPING: CGFloat = 25.0;

pub struct Notch {
    panel: Retained<NSPanel>,
    shape: Retained<CAShapeLayer>,
    icon: Retained<CALayer>,
    label: Retained<CATextLayer>,
    dot: Retained<CALayer>,
    bars: Vec<Retained<CALayer>>,
    claude_glyph: Option<Retained<NSImage>>,
    width: CGFloat,
    height: CGFloat,
    model: NotchModel,
    /// Bumped on every render, so a collapse that finishes after the notch
    /// has opened again doesn't hide it.
    generation: Rc<Cell<u64>>,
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
        let width = notch_width + 2.0 * (WING + EAR);
        let scale = screen.backingScaleFactor();
        eprintln!(
            "peal-agent: notch {notch_width}×{height} pt on a {}×{} screen",
            frame.size.width, frame.size.height
        );

        let origin = CGPoint::new(
            frame.origin.x + (frame.size.width - width) / 2.0,
            frame.origin.y + frame.size.height - height,
        );
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            CGRect::new(origin, CGSize::new(width, height)),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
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
        // Phase 4 adds hover; until then every click goes through.
        panel.setIgnoresMouseEvents(true);

        let view = panel.contentView()?;
        view.setWantsLayer(true);
        let root = view.layer()?;
        // Top-down coordinates, so the path reads like the shape.
        root.setGeometryFlipped(true);

        let shape = CAShapeLayer::new();
        shape.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(width, height)));
        shape.setFillColor(Some(&rgb(0x000000)));
        shape.setOpacity(0.0);
        root.addSublayer(&shape);

        let icon = CALayer::new();
        icon.setFrame(CGRect::new(
            CGPoint::new(EAR + (WING - ICON) / 2.0, (height - ICON) / 2.0),
            CGSize::new(ICON, ICON),
        ));
        icon.setCornerRadius(5.0);
        icon.setMasksToBounds(true);
        icon.setContentsGravity(unsafe { kCAGravityResizeAspectFill });
        icon.setContentsScale(scale);
        icon.setBorderColor(Some(&rgb(0xE08A66)));
        root.addSublayer(&icon);

        let right_x = width - EAR - WING;
        let dot = CALayer::new();
        dot.setFrame(CGRect::new(
            CGPoint::new(right_x + 6.0, (height - DOT) / 2.0),
            CGSize::new(DOT, DOT),
        ));
        dot.setCornerRadius(DOT / 2.0);
        root.addSublayer(&dot);

        let label = CATextLayer::new();
        let label_height = 14.0;
        label.setFrame(CGRect::new(
            CGPoint::new(right_x + 6.0 + DOT + 5.0, (height - label_height) / 2.0),
            CGSize::new(WING - 6.0 - DOT - 5.0 - 2.0, label_height),
        ));
        let font = NSFont::systemFontOfSize_weight(LABEL_SIZE, unsafe { NSFontWeightSemibold });
        // NSFont is toll-free bridged to CTFont, which CATextLayer takes.
        unsafe { label.setFont(Some(&*(Retained::as_ptr(&font) as *const CFType))) };
        label.setFontSize(LABEL_SIZE);
        label.setContentsScale(scale);
        label.setAlignmentMode(unsafe { kCAAlignmentLeft });
        root.addSublayer(&label);

        let bars_width = 4.0 * BAR_WIDTH + 3.0 * BAR_GAP;
        let bars = (0..4)
            .map(|i| {
                let bar = CALayer::new();
                // Bottom edge: in the flipped root, y = 0 is the bottom of a sublayer's own bounds.
                bar.setAnchorPoint(CGPoint::new(0.5, 0.0));
                bar.setFrame(CGRect::new(
                    CGPoint::new(
                        right_x + (WING - bars_width) / 2.0 + i as CGFloat * (BAR_WIDTH + BAR_GAP),
                        (height - BAR_HEIGHT) / 2.0,
                    ),
                    CGSize::new(BAR_WIDTH, BAR_HEIGHT),
                ));
                bar.setCornerRadius(BAR_WIDTH / 2.0);
                bar.setBackgroundColor(Some(&rgb(0xF5F5F7)));
                root.addSublayer(&bar);
                bar
            })
            .collect();

        let claude_glyph = resources.and_then(|dir| image(&dir.join("Glyphs/claude.png")));
        let notch = Self {
            panel,
            shape,
            icon,
            label,
            dot,
            bars,
            claude_glyph,
            width,
            height,
            model: NotchModel::Idle,
            generation: Rc::default(),
        };
        notch.shape.setPath(Some(&notch.path(false)));
        notch.show_contents(false);
        notch.panel.orderFrontRegardless();
        Some(notch)
    }

    pub fn render(&mut self, model: &NotchModel) {
        if *model == self.model {
            return;
        }
        let opening = self.model == NotchModel::Idle;
        self.model = model.clone();
        self.generation.set(self.generation.get() + 1);
        let reduce_motion = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();

        match model {
            NotchModel::Idle => {
                self.show_contents(false);
                self.animate_to(self.path(false), reduce_motion, true);
            }
            NotchModel::Wings { left, right } => {
                if opening {
                    self.panel.orderFrontRegardless();
                    without_actions(|| {
                        self.shape.setPath(Some(&self.path(false)));
                        self.shape.setOpacity(1.0);
                    });
                }
                self.show_left(left);
                self.show_right(*right);
                self.animate_to(self.path(true), reduce_motion, false);
            }
        }
    }

    /// Notch-sized when closed, so the growth starts from the hardware's own
    /// outline; full width with both wings when open.
    fn path(&self, open: bool) -> CFRetained<CGMutablePath> {
        let (h, b) = (self.height, BOTTOM_RADIUS);
        let inset = if open { EAR } else { EAR + WING };
        let (x0, x1) = (inset, self.width - inset);
        let path = CGMutablePath::new();
        let p = Some(&*path);
        let none = std::ptr::null();
        unsafe {
            CGMutablePath::move_to_point(p, none, x0 - EAR, 0.0);
            CGMutablePath::add_quad_curve_to_point(p, none, x0, 0.0, x0, EAR);
            CGMutablePath::add_line_to_point(p, none, x0, h - b);
            CGMutablePath::add_quad_curve_to_point(p, none, x0, h, x0 + b, h);
            CGMutablePath::add_line_to_point(p, none, x1 - b, h);
            CGMutablePath::add_quad_curve_to_point(p, none, x1, h, x1, h - b);
            CGMutablePath::add_line_to_point(p, none, x1, EAR);
            CGMutablePath::add_quad_curve_to_point(p, none, x1, 0.0, x1 + EAR, 0.0);
        }
        CGMutablePath::close_subpath(p);
        path
    }

    fn animate_to(&self, path: CFRetained<CGMutablePath>, reduce_motion: bool, hide_after: bool) {
        CATransaction::begin();
        if hide_after {
            let shape = self.shape.clone();
            let generation = self.generation.clone();
            let expected = generation.get();
            let completion = RcBlock::new(move || {
                if generation.get() == expected {
                    without_actions(|| shape.setOpacity(0.0));
                }
            });
            unsafe { CATransaction::setCompletionBlock(Some(&completion)) };
        }
        if reduce_motion {
            CATransaction::setDisableActions(true);
            self.shape.setPath(Some(&path));
        } else {
            let spring = CASpringAnimation::animationWithKeyPath(Some(ns_string!("path")));
            spring.setMass(1.0);
            spring.setStiffness(STIFFNESS);
            spring.setDamping(DAMPING);
            spring.setDuration(spring.settlingDuration());
            unsafe { spring.setToValue(Some(cf_as_object(&path))) };
            self.shape.setPath(Some(&path));
            self.shape
                .addAnimation_forKey(&spring, Some(ns_string!("path")));
        }
        CATransaction::commit();
    }

    fn show_contents(&self, visible: bool) {
        let opacity = if visible { 1.0 } else { 0.0 };
        self.icon.setOpacity(opacity);
        self.label.setOpacity(opacity);
        self.dot.setOpacity(opacity);
        for bar in &self.bars {
            bar.setOpacity(opacity);
        }
    }

    fn show_left(&self, left: &Left) {
        let contents = match left {
            Left::Art(Some(path)) => image(path),
            Left::Art(None) => None,
            Left::Claude { .. } => self.claude_glyph.clone(),
        };
        unsafe {
            self.icon
                .setContents(contents.as_deref().map(|i| i.as_ref()))
        };
        self.icon.setBackgroundColor(Some(&rgb(0x23272F)));
        let ring = matches!(left, Left::Claude { needs_you: true });
        self.icon.setBorderWidth(if ring { 1.5 } else { 0.0 });
        self.icon.setOpacity(1.0);
    }

    fn show_right(&self, right: Right) {
        let (text, dot, color) = match right {
            Right::Meter => {
                self.label.setOpacity(0.0);
                self.dot.setOpacity(0.0);
                self.start_meter();
                return;
            }
            Right::Working(n) => (format!("{n} working"), 0x8E8E93, 0xC7C7CC),
            Right::Waiting(n) => (format!("{n} waiting"), 0xE08A66, 0xF0A07E),
        };
        self.stop_meter();
        unsafe {
            self.label
                .setString(Some(NSString::from_str(&text).as_ref()))
        };
        self.label.setForegroundColor(Some(&rgb(color)));
        self.dot.setBackgroundColor(Some(&rgb(dot)));
        self.label.setOpacity(1.0);
        self.dot.setOpacity(1.0);
    }

    /// Decorative: reading Spotify's real audio needs a Core Audio tap and
    /// a permission. Runs in the render server, so Peal does no work per frame.
    fn start_meter(&self) {
        let ease =
            CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionEaseInEaseOut });
        for (bar, duration) in self.bars.iter().zip([0.42, 0.55, 0.38, 0.5]) {
            bar.setOpacity(1.0);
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

    fn stop_meter(&self) {
        for bar in &self.bars {
            bar.removeAllAnimations();
            bar.setOpacity(0.0);
        }
    }
}

impl Drop for Notch {
    fn drop(&mut self) {
        self.panel.orderOut(None);
    }
}

fn without_actions(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}

fn image(path: &Path) -> Option<Retained<NSImage>> {
    NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(path.to_str()?))
}

fn rgb(hex: u32) -> CFRetained<CGColor> {
    let channel = |shift: u32| f64::from((hex >> shift) & 0xFF) / 255.0;
    CGColor::new_srgb(channel(16), channel(8), channel(0), 1.0)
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
