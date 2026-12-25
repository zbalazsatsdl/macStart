//! Marking a piece of a window. A still picture of the window covers it, and
//! the user drags a rectangle on that.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSColor, NSCursor, NSEvent, NSFont, NSImage, NSPanel, NSTextAlignment, NSView,
};
use objc2_foundation::{NSPoint, NSRect};

use super::lazy::Panel;
use super::{draw, make_overlay};
use crate::app;
use crate::geometry::Rect;

/// Anything smaller was not meant as a selection.
const SMALLEST: f64 = 8.0;

/// The rectangle between two corners, within a window of the given size.
fn between(a: NSPoint, b: NSPoint, (w, h): (f64, f64)) -> Rect {
    let (ax, bx) = (a.x.clamp(0.0, w), b.x.clamp(0.0, w));
    let (ay, by) = (a.y.clamp(0.0, h), b.y.clamp(0.0, h));
    let corner = (ax.min(bx).floor(), ay.min(by).floor());
    Rect::new(corner.0, corner.1, (ax - bx).abs().ceil(), (ay - by).abs().ceil())
}

define_class!(
    // SAFETY: overrides keep NSPanel's contracts; no Drop impl.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "MacStartPickerPanel"]
    struct KeyPanel;

    impl KeyPanel {
        /// Borderless panels normally do not get key presses.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        /// The user turned to something else.
        #[unsafe(method(resignKeyWindow))]
        fn resign_key(&self) {
            // SAFETY: the override passes the call on.
            let () = unsafe { msg_send![super(self), resignKeyWindow] };
            finish(None);
        }

        /// The Escape key.
        #[unsafe(method(cancelOperation:))]
        fn cancel(&self, _sender: Option<&AnyObject>) {
            finish(None);
        }
    }
);

fn finish(rect: Option<Rect>) {
    if let Some(app) = app::controller() {
        app.slice_chosen(rect);
    }
}

#[derive(Default)]
pub struct Ivars {
    image: RefCell<Option<Retained<NSImage>>>,
    /// Where the drag began, and where it is now.
    corners: Cell<Option<(NSPoint, NSPoint)>>,
}

define_class!(
    // SAFETY: overrides keep NSView's contracts; no Drop impl.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MacStartPickerView"]
    #[ivars = Ivars]
    pub struct PickerView;

    impl PickerView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            self.addCursorRect_cursor(self.bounds(), &NSCursor::crosshairCursor());
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.draw();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let p = self.convertPoint_fromView(event.locationInWindow(), None);
            self.ivars().corners.set(Some((p, p)));
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            let p = self.convertPoint_fromView(event.locationInWindow(), None);
            if let Some((start, _)) = self.ivars().corners.get() {
                self.ivars().corners.set(Some((start, p)));
                self.setNeedsDisplay(true);
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            let marked = self.marked();
            self.ivars().corners.set(None);
            self.setNeedsDisplay(true);
            if marked.is_some_and(|r| r.w >= SMALLEST && r.h >= SMALLEST) {
                finish(marked);
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _event: &NSEvent) {
            finish(None);
        }
    }
);

impl PickerView {
    fn marked(&self) -> Option<Rect> {
        let size = self.bounds().size;
        self.ivars().corners.get().map(|(a, b)| between(a, b, (size.width, size.height)))
    }

    fn draw(&self) {
        let v = self.ivars();
        let size = self.bounds().size;
        let all = Rect::new(0.0, 0.0, size.width, size.height);
        let image = v.image.borrow();
        let Some(image) = image.as_ref() else { return };
        draw::image(image, all, 1.0);
        draw::fill(all, 0.0, &NSColor::blackColor().colorWithAlphaComponent(0.45));
        draw::outline(all, 0.0, &NSColor::controlAccentColor());
        if let Some(marked) = self.marked().filter(|r| r.w > 0.0 && r.h > 0.0) {
            draw::clipped(marked, 0.0, || draw::image(image, all, 1.0));
            draw::outline(marked.inset(-1.0, -1.0), 0.0, &NSColor::whiteColor());
            return;
        }
        let hint = "Drag over the part to pin. Esc cancels.";
        let font = NSFont::systemFontOfSize(14.0);
        let (w, h) = draw::text_size(hint, &font);
        let (cx, cy) = all.center();
        let pill = Rect::new(cx - w / 2.0 - 14.0, cy - h / 2.0 - 7.0, w + 28.0, h + 14.0);
        draw::fill(pill, pill.h / 2.0, &NSColor::blackColor().colorWithAlphaComponent(0.75));
        draw::text(hint, pill, &font, &NSColor::whiteColor(), NSTextAlignment::Center);
    }
}

pub struct Picker {
    panel: Retained<KeyPanel>,
    view: Retained<PickerView>,
}

impl Panel for Picker {
    fn new(mtm: MainThreadMarker) -> Self {
        let panel = KeyPanel::alloc(mtm).set_ivars(());
        // SAFETY: NSPanel's plain initializer.
        let panel: Retained<KeyPanel> = unsafe { msg_send![super(panel), init] };
        make_overlay(&panel);
        let view = PickerView::alloc(mtm).set_ivars(Ivars::default());
        // SAFETY: NSView's designated initializer.
        let view: Retained<PickerView> =
            unsafe { msg_send![super(view), initWithFrame: NSRect::ZERO] };
        panel.setContentView(Some(&view));
        Self { panel, view }
    }

    fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }
}

impl Picker {
    /// Covers a window, whose frame is in AppKit screen coordinates, with a
    /// picture of it. The answer goes to `Controller::slice_chosen`.
    pub fn show(&self, image: Retained<NSImage>, frame: NSRect) {
        self.view.ivars().image.replace(Some(image));
        self.view.ivars().corners.set(None);
        self.panel.setFrame_display(frame, true);
        self.panel.makeKeyAndOrderFront(None);
        self.panel.orderFrontRegardless();
    }

    pub fn hide(&self) {
        if self.panel.isVisible() {
            self.panel.orderOut(None);
            self.view.ivars().image.take();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_works_in_any_direction_and_stays_inside() {
        let (a, b) = (NSPoint::new(50.0, 80.0), NSPoint::new(-20.0, 20.5));
        let marked = between(a, b, (400.0, 300.0));
        assert_eq!(marked, Rect::new(0.0, 20.0, 50.0, 60.0));
        assert_eq!(between(b, a, (400.0, 300.0)), marked);
    }
}
