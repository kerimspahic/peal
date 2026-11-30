//! Arrivals on screens without a notch: a pill that drops from the top
//! centre, just under the menu bar, and rises away after a few seconds. It
//! sits over real content, so it's glass on macOS 26 and a HUD material
//! before that. Live state stays in the notch; the pill only announces.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSFont, NSFontWeightBold, NSFontWeightRegular,
    NSGlassEffectView, NSImage, NSImageScaling, NSImageView, NSLineBreakMode, NSPanel, NSScreen,
    NSTextField, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSVisualEffectView, NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::CGFloat;
use objc2_foundation::{NSNumber, NSString, ns_string};
use objc2_quartz_core::{
    CABasicAnimation, CAMediaTiming, CAMediaTimingFunction, CASpringAnimation, CATransaction,
    kCAMediaTimingFunctionEaseIn,
};

use crate::banner::{Activate, Banner};
use crate::notch::{self, ARRIVAL_WIDTH, rect};

const HEIGHT: CGFloat = 52.0;
const GAP: CGFloat = 8.0;
/// How far above its resting place the pill starts, hidden by the window's
/// top edge, so it drops out from under the menu bar.
const RISE: CGFloat = HEIGHT + GAP;

define_class!(
    /// The pill's content: a click takes you to what it announced. Its
    /// identifier is the pill's index.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "PealPillView"]
    struct PillView;

    unsafe impl NSObjectProtocol for PillView {}

    impl PillView {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            let id: Option<Retained<NSString>> = unsafe { msg_send![self, identifier] };
            if let Some(index) = id.and_then(|id| id.to_string().parse().ok()) {
                crate::pill_clicked(index);
            }
        }

        // Peal is never the active app, so without this the first click
        // would only bring the window forward.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
    }
);

pub struct Pill {
    mtm: MainThreadMarker,
    panel: Retained<NSPanel>,
    effect: Retained<NSView>,
    glass: Option<Retained<NSGlassEffectView>>,
    content: Option<Retained<NSView>>,
    claude_glyph: Option<Retained<NSImage>>,
    default_glyph: Option<Retained<NSImage>>,
    index: usize,
    arrival: u64,
    /// Where a click on the arrival takes you.
    target: Option<Activate>,
    /// Bumped per arrival, so a pill rising away from an old one doesn't hide
    /// the next.
    generation: Rc<Cell<u64>>,
}

/// One pill for every screen without a notch.
pub fn build(mtm: MainThreadMarker, resources: Option<&Path>) -> Vec<Pill> {
    NSScreen::screens(mtm)
        .iter()
        .filter(|screen| screen.safeAreaInsets().top <= 0.0)
        .enumerate()
        .map(|(index, screen)| Pill::new(mtm, &screen, index, resources))
        .collect()
}

impl Pill {
    fn new(
        mtm: MainThreadMarker,
        screen: &NSScreen,
        index: usize,
        resources: Option<&Path>,
    ) -> Self {
        let frame = screen.frame();
        // Under the menu bar, where this screen has one.
        let visible = screen.visibleFrame();
        let top = visible.origin.y + visible.size.height;
        let center = frame.origin.x + frame.size.width / 2.0;
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            rect(
                center - ARRIVAL_WIDTH / 2.0,
                top - GAP - HEIGHT,
                ARRIVAL_WIDTH,
                HEIGHT,
            ),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        notch::overlay(&panel);
        panel.setIgnoresMouseEvents(true);

        let bounds = rect(0.0, 0.0, ARRIVAL_WIDTH, HEIGHT);
        let (effect, glass) = effect_view(mtm, bounds);
        if let Some(root) = panel.contentView() {
            root.setWantsLayer(true);
            root.addSubview(&effect);
        }
        let glyph =
            |name: &str| resources.and_then(|dir| notch::image(&dir.join("Glyphs").join(name)));
        Self {
            mtm,
            panel,
            effect,
            glass,
            content: None,
            claude_glyph: glyph("claude.png"),
            default_glyph: glyph("default.png"),
            index,
            arrival: 0,
            target: None,
            generation: Rc::default(),
        }
    }

    pub fn arrive(&mut self, banner: &Banner) {
        self.arrival = notch::token();
        self.generation.set(notch::token());
        let picture = notch::picture(banner, &self.claude_glyph, &self.default_glyph);
        let content = self.content_view(&banner.title, &banner.line(), picture.as_deref());
        match &self.glass {
            Some(glass) => glass.setContentView(Some(&content)),
            None => {
                if let Some(old) = self.content.take() {
                    old.removeFromSuperview();
                }
                self.effect.addSubview(&content);
            }
        }
        self.content = Some(content);
        self.target = banner.activate.clone();
        self.panel.setIgnoresMouseEvents(self.target.is_none());
        self.panel.orderFrontRegardless();
        crate::space::pin(&self.panel);
        self.drop_in();
        let (index, arrival) = (self.index, self.arrival);
        let hold = notch::arrival_time(banner.origin);
        let when = DispatchTime::try_from(hold).unwrap_or(DispatchTime::NOW);
        let _ = DispatchQueue::main().after(when, move || crate::pill_done(index, arrival));
    }

    pub fn done(&mut self, arrival: u64) {
        if arrival == self.arrival {
            self.rise_away();
        }
    }

    /// The pill was clicked: it rises away, and hands back where to go.
    pub fn take_target(&mut self) -> Option<Activate> {
        let target = self.target.take()?;
        self.rise_away();
        Some(target)
    }

    /// Another surface answered the click: this one goes too.
    pub fn dismiss(&mut self) {
        if self.target.take().is_some() {
            self.rise_away();
        }
    }

    fn drop_in(&self) {
        let Some(layer) = self.effect.layer() else {
            return;
        };
        notch::without_actions(|| layer.setOpacity(1.0));
        let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
        unsafe {
            fade.setFromValue(Some(NSNumber::new_f64(0.0).as_ref()));
            fade.setToValue(Some(NSNumber::new_f64(1.0).as_ref()));
        }
        fade.setDuration(0.2);
        layer.addAnimation_forKey(&fade, Some(ns_string!("fade")));
        if reduce_motion() {
            return;
        }
        let spring =
            CASpringAnimation::animationWithKeyPath(Some(ns_string!("transform.translation.y")));
        spring.setMass(1.0);
        spring.setStiffness(247.0);
        spring.setDamping(25.0);
        unsafe {
            spring.setFromValue(Some(NSNumber::new_f64(RISE).as_ref()));
            spring.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
        }
        spring.setDuration(spring.settlingDuration());
        layer.addAnimation_forKey(&spring, Some(ns_string!("drop")));
    }

    fn rise_away(&self) {
        self.panel.setIgnoresMouseEvents(true);
        let Some(layer) = self.effect.layer() else {
            return;
        };
        let generation = self.generation.get();
        CATransaction::begin();
        let done = {
            let panel = self.panel.clone();
            let counter = self.generation.clone();
            RcBlock::new(move || {
                if counter.get() == generation {
                    panel.orderOut(None);
                }
            })
        };
        unsafe { CATransaction::setCompletionBlock(Some(&done)) };
        let ease = CAMediaTimingFunction::functionWithName(unsafe { kCAMediaTimingFunctionEaseIn });
        let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
        unsafe {
            fade.setFromValue(Some(NSNumber::new_f64(1.0).as_ref()));
            fade.setToValue(Some(NSNumber::new_f64(0.0).as_ref()));
        }
        fade.setDuration(0.25);
        fade.setTimingFunction(Some(&ease));
        layer.addAnimation_forKey(&fade, Some(ns_string!("fade")));
        if !reduce_motion() {
            let rise =
                CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.translation.y")));
            unsafe {
                rise.setFromValue(Some(NSNumber::new_f64(0.0).as_ref()));
                rise.setToValue(Some(NSNumber::new_f64(RISE).as_ref()));
            }
            rise.setDuration(0.25);
            rise.setTimingFunction(Some(&ease));
            layer.addAnimation_forKey(&rise, Some(ns_string!("drop")));
        }
        notch::without_actions(|| layer.setOpacity(0.0));
        CATransaction::commit();
    }

    fn content_view(&self, title: &str, line: &str, picture: Option<&NSImage>) -> Retained<NSView> {
        let frame = rect(0.0, 0.0, ARRIVAL_WIDTH, HEIGHT);
        let view: Retained<PillView> =
            unsafe { msg_send![PillView::alloc(self.mtm), initWithFrame: frame] };
        let index = NSString::from_str(&self.index.to_string());
        let _: () = unsafe { msg_send![&*view, setIdentifier: &*index] };
        let art =
            NSImageView::initWithFrame(NSImageView::alloc(self.mtm), rect(9.0, 9.0, 34.0, 34.0));
        art.setImage(picture);
        art.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        art.setWantsLayer(true);
        if let Some(layer) = art.layer() {
            layer.setCornerRadius(17.0);
            layer.setMasksToBounds(true);
        }
        view.addSubview(&art);
        let text_width = ARRIVAL_WIDTH - 52.0 - 22.0;
        let primary = self.label(title, 13.0, true, &NSColor::labelColor());
        primary.setFrame(rect(52.0, 26.0, text_width, 17.0));
        view.addSubview(&primary);
        let secondary = self.label(line, 12.0, false, &NSColor::secondaryLabelColor());
        secondary.setFrame(rect(52.0, 9.0, text_width, 16.0));
        view.addSubview(&secondary);
        Retained::into_super(view)
    }

    /// System label colours, not the notch's fixed ones: glass takes on what
    /// is behind it, in light mode and dark.
    fn label(
        &self,
        text: &str,
        size: CGFloat,
        bold: bool,
        color: &NSColor,
    ) -> Retained<NSTextField> {
        let label = NSTextField::labelWithString(&NSString::from_str(text), self.mtm);
        let weight = unsafe {
            if bold {
                NSFontWeightBold
            } else {
                NSFontWeightRegular
            }
        };
        label.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
        label.setTextColor(Some(color));
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        label
    }
}

impl Drop for Pill {
    fn drop(&mut self) {
        self.panel.orderOut(None);
    }
}

/// `NSGlassEffectView` where the class exists (macOS 26), looked up at run
/// time because Peal still launches on 13; a HUD-material visual effect view
/// otherwise.
fn effect_view(
    mtm: MainThreadMarker,
    frame: objc2_core_foundation::CGRect,
) -> (Retained<NSView>, Option<Retained<NSGlassEffectView>>) {
    let radius = frame.size.height / 2.0;
    if notch::has_glass() {
        let glass = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), frame);
        glass.setCornerRadius(radius);
        glass.setWantsLayer(true);
        return (Retained::into_super(glass.clone()), Some(glass));
    }
    let effect = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), frame);
    effect.setMaterial(NSVisualEffectMaterial::HUDWindow);
    effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect.setState(NSVisualEffectState::Active);
    effect.setWantsLayer(true);
    if let Some(layer) = effect.layer() {
        layer.setCornerRadius(radius);
        layer.setMasksToBounds(true);
    }
    (Retained::into_super(effect), None)
}

fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}
