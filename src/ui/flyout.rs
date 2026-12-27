//! The panel above a button: its windows, with previews if allowed, or just
//! the app's name if it has none here.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::{
    NSColor, NSEvent, NSFont, NSImage, NSPanel, NSTextAlignment, NSTrackingArea,
    NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{NSPoint, NSRect};

use super::lazy::Panel;
use super::{Glass, above, draw, glass_panel, icons};
use crate::app;
use crate::geometry::Rect;
use crate::layout::Item;
use crate::model::{DisplayId, Window, WindowId};

const GAP: f64 = 8.0;
const PAD: f64 = 6.0;
const ROW: (f64, f64) = (260.0, 34.0);
const CARD: (f64, f64) = (216.0, 162.0);
/// Largest preview, in points.
pub const PREVIEW: (f64, f64) = (200.0, 120.0);

/// Sizes of the flyout and of its cards.
#[derive(Debug, PartialEq)]
struct Plan {
    size: (f64, f64),
    cards: Vec<Rect>,
    previews: bool,
}

/// Previews sit side by side. If they do not fit the screen, or are not
/// allowed, there is a list instead.
fn plan(count: usize, previews: bool, max_width: f64) -> Plan {
    let wide = 2.0 * PAD + CARD.0 * count as f64;
    if previews && wide <= max_width {
        let cards = (0..count).map(|i| Rect::new(PAD + CARD.0 * i as f64, PAD, CARD.0, CARD.1));
        Plan { size: (wide, 2.0 * PAD + CARD.1), cards: cards.collect(), previews: true }
    } else {
        let cards = (0..count).map(|i| Rect::new(PAD, PAD + ROW.1 * i as f64, ROW.0, ROW.1));
        let size = (2.0 * PAD + ROW.0, 2.0 * PAD + ROW.1 * count as f64);
        Plan { size, cards: cards.collect(), previews: false }
    }
}

fn close_button(card: Rect) -> Rect {
    Rect::new(card.right() - 28.0, card.y + 5.0, 24.0, 24.0)
}

pub struct Flyout {
    view: Retained<FlyoutView>,
    panel: Retained<NSPanel>,
    /// The bar and the id of the item it belongs to, while it is open.
    open: RefCell<Option<(DisplayId, String)>>,
}

impl Panel for Flyout {
    fn new(mtm: MainThreadMarker) -> Self {
        let view = FlyoutView::new(mtm);
        let (panel, _) = glass_panel(mtm, &view, Glass::Flyout { radius: 12.0 });
        panel.setHasShadow(true);
        Self { view, panel, open: RefCell::new(None) }
    }

    fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }
}

impl Flyout {
    pub fn owner(&self) -> Option<(DisplayId, String)> {
        self.open.borrow().clone()
    }

    /// Shows or updates the flyout above a button. `button` and `screen` are in
    /// AppKit screen coordinates.
    pub fn show(
        &self,
        display: DisplayId,
        item: &Item,
        button: NSRect,
        screen: NSRect,
        previews: bool,
    ) {
        let max_width = screen.size.width - 2.0 * GAP;
        let size = self.view.set_content(item, previews, max_width);
        self.panel.setFrame_display(above(button, screen, size), true);
        self.panel.invalidateShadow();
        self.panel.orderFrontRegardless();
        self.open.replace(Some((display, item.id.clone())));
    }

    pub fn close(&self) {
        if self.open.take().is_some() {
            self.panel.orderOut(None);
            let v = self.view.ivars();
            v.hover.set(None);
            v.content.take();
            // Previews are the largest thing that MacStart holds, and new ones
            // take a moment.
            v.images.borrow_mut().clear();
        }
    }

    /// Adds a preview, if its window is still showing here.
    pub fn set_image(&self, id: WindowId, image: Retained<NSImage>) {
        let v = self.view.ivars();
        let shows = |c: &Content| c.windows.iter().any(|w| w.id == id);
        if v.content.borrow().as_ref().is_some_and(shows) {
            v.images.borrow_mut().insert(id, image);
            self.view.setNeedsDisplay(true);
        }
    }
}

struct Content {
    name: String,
    path: Option<String>,
    windows: Vec<Window>,
    /// The paired ones, and the color of each pair.
    paired: Vec<(WindowId, usize)>,
    plan: Plan,
}

pub struct Ivars {
    content: RefCell<Option<Content>>,
    hover: Cell<Option<NSPoint>>,
    images: RefCell<HashMap<WindowId, Retained<NSImage>>>,
}

define_class!(
    // SAFETY: overrides keep NSView's contracts; no Drop impl.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MacStartFlyoutView"]
    #[ivars = Ivars]
    pub struct FlyoutView;

    impl FlyoutView {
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
            self.hovered(event);
            if let Some(app) = app::controller() {
                app.flyout_entered();
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.hovered(event);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hover.set(None);
            self.setNeedsDisplay(true);
            if let Some(app) = app::controller() {
                app.flyout_exited();
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let p = self.point(event);
            let card = self.card_at(p);
            let picked = self.ivars().content.borrow().as_ref().and_then(|c| {
                card.map(|(i, close)| (c.windows[i].clone(), close))
            });
            if let (Some((window, close)), Some(app)) = (picked, app::controller()) {
                app.picked(&window, close);
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            let p = self.point(event);
            let card = self.card_at(p);
            let window = self.ivars().content.borrow().as_ref().and_then(|c| {
                card.map(|(i, _)| c.windows[i].clone())
            });
            if let (Some(window), Some(app)) = (window, app::controller()) {
                app.show_window_menu(self, &window, p);
            }
        }
    }
);

impl FlyoutView {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            content: RefCell::new(None),
            hover: Cell::new(None),
            images: RefCell::default(),
        });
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

    /// Returns the size the view needs.
    pub fn set_content(&self, item: &Item, previews: bool, max_width: f64) -> (f64, f64) {
        let mut plan = plan(item.windows.len(), previews, max_width);
        if item.windows.is_empty() {
            let (w, h) = draw::text_size(&item.name, &Self::font());
            plan.size = (w + 20.0, h + 12.0);
        }
        let size = plan.size;
        let shown = |id: &WindowId| item.windows.iter().any(|w| w.id == *id);
        self.ivars().images.borrow_mut().retain(|id, _| shown(id));
        self.ivars().content.replace(Some(Content {
            name: item.name.clone(),
            path: item.path.clone(),
            windows: item.windows.clone(),
            paired: item.paired.clone(),
            plan,
        }));
        self.setNeedsDisplay(true);
        size
    }

    fn font() -> Retained<NSFont> {
        NSFont::systemFontOfSize(12.0)
    }

    fn point(&self, event: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }

    fn hovered(&self, event: &NSEvent) {
        let p = self.point(event);
        let before = self.ivars().hover.replace(Some(p));
        if before.and_then(|p| self.card_at(p)) != self.card_at(p) {
            self.setNeedsDisplay(true);
        }
    }

    /// The window at a point, and whether that is its close button.
    fn card_at(&self, p: NSPoint) -> Option<(usize, bool)> {
        let content = self.ivars().content.borrow();
        let cards = &content.as_ref()?.plan.cards;
        let i = cards.iter().position(|r| r.contains(p.x, p.y))?;
        Some((i, close_button(cards[i]).contains(p.x, p.y)))
    }

    fn draw(&self) {
        let v = self.ivars();
        let content = v.content.borrow();
        let Some(c) = content.as_ref() else { return };
        let label = NSColor::labelColor();
        let font = Self::font();
        if c.windows.is_empty() {
            let all = Rect::new(0.0, 0.0, c.plan.size.0, c.plan.size.1);
            draw::text(&c.name, all, &font, &label, NSTextAlignment::Center);
            return;
        }
        let icon = |size, rect| icons::draw(c.path.as_deref(), size, rect);
        for (window, card) in c.windows.iter().zip(&c.plan.cards) {
            let hover = v.hover.get().filter(|p| card.contains(p.x, p.y));
            if hover.is_some() {
                draw::fill(card.inset(1.0, 1.0), 5.0, &label.colorWithAlphaComponent(0.1));
            }
            icon(16.0, Rect::new(card.x + 8.0, card.y + 9.0, 16.0, 16.0));
            if let Some((_, color)) = c.paired.iter().find(|(id, _)| *id == window.id) {
                let dot = Rect::new(card.x + 18.0, card.y + 19.0, 8.0, 8.0);
                draw::fill(dot, 4.0, &draw::pair_color(*color));
                draw::outline(dot, 4.0, &NSColor::whiteColor());
            }
            let title = window.title.as_deref().unwrap_or(&c.name);
            let line = Rect::new(card.x + 30.0, card.y, card.w - 60.0, 34.0);
            let color =
                if window.minimized { NSColor::secondaryLabelColor() } else { label.clone() };
            draw::text(title, line, &font, &color, NSTextAlignment::Left);
            if let Some(p) = hover {
                let button = close_button(*card);
                if button.contains(p.x, p.y) {
                    draw::fill(button, 4.0, &NSColor::systemRedColor());
                }
                draw::text("✕", button, &font, &label, NSTextAlignment::Center);
            }
            if c.plan.previews {
                let area = Rect::new(card.x + 8.0, card.y + 34.0, PREVIEW.0, PREVIEW.1);
                match v.images.borrow().get(&window.id) {
                    Some(preview) => draw::image(preview, area, 1.0),
                    None => icon(48.0, area.inset(76.0, 36.0)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_fall_back_to_a_list() {
        let few = plan(3, true, 1900.0);
        assert!(few.previews && few.cards.len() == 3);
        assert_eq!(few.size, (2.0 * PAD + 3.0 * CARD.0, 2.0 * PAD + CARD.1));
        assert!(!plan(3, false, 1900.0).previews);
        let many = plan(20, true, 1900.0);
        assert!(!many.previews);
        assert_eq!(many.cards[19].bottom() + PAD, many.size.1);
    }
}
