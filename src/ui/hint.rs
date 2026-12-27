//! The small panel above a button that suggests pairing two windows.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::{
    NSColor, NSEvent, NSFont, NSPanel, NSTextAlignment, NSTrackingArea, NSTrackingAreaOptions,
    NSView,
};
use objc2_foundation::{NSPoint, NSRect};

use super::lazy::Panel;
use super::{Glass, above, draw, glass_panel, icons};
use crate::app;
use crate::geometry::Rect;

/// A window that the suggestion is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Of its app.
    pub path: Option<String>,
    pub title: String,
}

pub const SIZE: (f64, f64) = (300.0, 142.0);
const PAD: f64 = 12.0;
const ROW: f64 = 22.0;

/// The buttons: the one that agrees, and the other one.
fn buttons() -> [Rect; 2] {
    const SPACE: f64 = 8.0;
    const HEIGHT: f64 = 24.0;
    let width = (SIZE.0 - 2.0 * PAD - SPACE) / 2.0;
    let y = SIZE.1 - PAD - HEIGHT;
    let button = |x| Rect::new(x, y, width, HEIGHT);
    [button(PAD + width + SPACE), button(PAD)]
}

pub struct Hint {
    view: Retained<HintView>,
    panel: Retained<NSPanel>,
}

impl Panel for Hint {
    fn new(mtm: MainThreadMarker) -> Self {
        let view = HintView::new(mtm);
        let (panel, _) = glass_panel(mtm, &view, Glass::Flyout { radius: 12.0 });
        panel.setHasShadow(true);
        Self { view, panel }
    }

    fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }
}

impl Hint {
    /// Shows the suggestion above a button. `button` and `screen` are in AppKit
    /// screen coordinates.
    pub fn show(&self, rows: [Row; 2], button: NSRect, screen: NSRect) {
        self.view.set_rows(rows);
        self.panel.setFrame_display(above(button, screen, SIZE), true);
        self.panel.invalidateShadow();
        self.panel.orderFrontRegardless();
    }

    pub fn close(&self) {
        self.view.ivars().hover.set(None);
        self.panel.orderOut(None);
    }

    pub fn is_pointed_at(&self) -> bool {
        self.view.ivars().hover.get().is_some()
    }
}

#[derive(Default)]
pub struct Ivars {
    rows: RefCell<Vec<Row>>,
    hover: Cell<Option<NSPoint>>,
}

define_class!(
    // SAFETY: overrides keep NSView's contracts; no Drop impl.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MacStartHintView"]
    #[ivars = Ivars]
    pub struct HintView;

    impl HintView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.draw();
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.hovered(Some(self.point(event)));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.hovered(Some(self.point(event)));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.hovered(None);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let p = self.point(event);
            let hit = buttons().iter().position(|b| b.contains(p.x, p.y));
            if let (Some(i), Some(app)) = (hit, app::controller()) {
                app.answer_hint(i == 0);
            }
        }
    }
);

impl HintView {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::default());
        // SAFETY: NSView's designated initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        // SAFETY: as for the bar's tracking area.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&this),
                None,
            )
        };
        this.addTrackingArea(&area);
        this
    }

    pub fn set_rows(&self, rows: [Row; 2]) {
        self.ivars().rows.replace(rows.into());
        self.setNeedsDisplay(true);
    }

    fn point(&self, event: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }

    fn hovered(&self, p: Option<NSPoint>) {
        self.ivars().hover.set(p);
        self.setNeedsDisplay(true);
    }

    fn draw(&self) {
        let label = NSColor::labelColor();
        let line = |y, h| Rect::new(PAD, y, SIZE.0 - 2.0 * PAD, h);
        let bold = NSFont::boldSystemFontOfSize(13.0);
        draw::text("Pair these windows?", line(9.0, 18.0), &bold, &label, NSTextAlignment::Left);
        let font = NSFont::systemFontOfSize(12.0);
        let mut y = 31.0;
        for row in self.ivars().rows.borrow().iter() {
            let line = line(y, ROW);
            icons::draw(row.path.as_deref(), 16.0, Rect::new(line.x, line.y + 3.0, 16.0, 16.0));
            let text = Rect::new(line.x + 22.0, line.y, line.w - 22.0, line.h);
            draw::text(&row.title, text, &font, &label, NSTextAlignment::Left);
            y += ROW;
        }
        let small = NSFont::systemFontOfSize(11.0);
        let quiet = NSColor::secondaryLabelColor();
        let note = "Clicking one app then leads to the other window.";
        draw::text(note, line(y + 3.0, 16.0), &small, &quiet, NSTextAlignment::Left);

        let hover = self.ivars().hover.get();
        for (i, (rect, title)) in buttons().into_iter().zip(["Pair", "No Thanks"]).enumerate() {
            let pointed_at = hover.is_some_and(|p| rect.contains(p.x, p.y));
            let (back, ink) = if i == 0 {
                (NSColor::controlAccentColor(), NSColor::whiteColor())
            } else {
                (label.colorWithAlphaComponent(0.1), label.clone())
            };
            draw::fill(rect, 6.0, &back);
            if pointed_at {
                draw::fill(rect, 6.0, &label.colorWithAlphaComponent(0.12));
            }
            draw::text(title, rect, &font, &ink, NSTextAlignment::Center);
        }
    }
}
