//! The small map of the monitors that shows an earlier arrangement of windows.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSColor, NSFont, NSPanel, NSTextAlignment, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::lazy::Panel;
use super::{Glass, draw, glass_panel, icons};
use crate::geometry::Rect;

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub frame: Rect,
    pub path: Option<String>,
    /// It is somewhere else now.
    pub moved: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub title: String,
    pub note: String,
    pub displays: Vec<Rect>,
    pub tiles: Vec<Tile>,
}

const PAD: f64 = 14.0;
const LINE: f64 = 22.0;
/// The largest size of the map itself.
const MAP: (f64, f64) = (420.0, 170.0);
const GAP: f64 = 8.0;

/// Fits the monitors into a map. Returns the scale, and their common origin.
fn fit(displays: &[Rect]) -> (f64, Rect) {
    let edge = |f: fn(&Rect) -> f64, pick: fn(f64, f64) -> f64| {
        displays.iter().map(f).reduce(pick).unwrap_or(0.0)
    };
    let (x, y) = (edge(|d| d.x, f64::min), edge(|d| d.y, f64::min));
    let (right, bottom) = (edge(Rect::right, f64::max), edge(Rect::bottom, f64::max));
    let all = Rect::new(x, y, (right - x).max(1.0), (bottom - y).max(1.0));
    ((MAP.0 / all.w).min(MAP.1 / all.h), all)
}

define_class!(
    // SAFETY: overrides keep NSView's contracts; no Drop impl.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MacStartMapView"]
    #[ivars = RefCell<Look>]
    pub struct MapView;

    impl MapView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.draw();
        }
    }
);

impl MapView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::default());
        // SAFETY: NSView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    fn draw(&self) {
        let look = self.ivars().borrow();
        let label = NSColor::labelColor();
        let (scale, all) = fit(&look.displays);
        let place = |r: &Rect| {
            let (x, y) = ((r.x - all.x) * scale, (r.y - all.y) * scale);
            Rect::new(PAD + x, PAD + LINE + y, r.w * scale, r.h * scale)
        };
        let width = self.bounds().size.width;
        let line = |y| Rect::new(PAD, y, width - 2.0 * PAD, LINE - 4.0);
        let bold = NSFont::boldSystemFontOfSize(13.0);
        draw::text(&look.title, line(PAD - 4.0), &bold, &label, NSTextAlignment::Center);
        for display in &look.displays {
            let screen = place(display).inset(1.5, 1.5);
            draw::fill(screen, 4.0, &label.colorWithAlphaComponent(0.08));
            draw::clipped(screen, 4.0, || {
                // The order of the windows is not known. Small ones on top.
                let mut tiles: Vec<&Tile> = look.tiles.iter().collect();
                tiles.sort_by(|a, b| (b.frame.w * b.frame.h).total_cmp(&(a.frame.w * a.frame.h)));
                tiles.retain(|t| t.frame.overlap_area(display) > 0.0);
                for tile in &tiles {
                    let r = place(&tile.frame);
                    let edge =
                        if tile.moved { NSColor::controlAccentColor() } else { label.clone() };
                    let paper = NSColor::windowBackgroundColor().colorWithAlphaComponent(0.85);
                    draw::fill(r, 3.0, &paper);
                    let strength = if tile.moved { 1.0 } else { 0.35 };
                    draw::outline(r, 3.0, &edge.colorWithAlphaComponent(strength));
                }
                // No window hides the icon of another one.
                for tile in &tiles {
                    let r = place(&tile.frame);
                    let (cx, cy) = r.center();
                    let side = (r.w.min(r.h) * 0.6).min(28.0);
                    let icon = Rect::new(cx - side / 2.0, cy - side / 2.0, side, side);
                    icons::draw(tile.path.as_deref(), side.ceil(), icon);
                }
            });
            draw::outline(screen, 4.0, &label.colorWithAlphaComponent(0.4));
        }
        let y = PAD + LINE + all.h * scale + 4.0;
        let small = NSFont::systemFontOfSize(11.0);
        let quiet = NSColor::secondaryLabelColor();
        draw::text(&look.note, line(y), &small, &quiet, NSTextAlignment::Center);
    }
}

pub struct Map {
    panel: Retained<NSPanel>,
    view: Retained<MapView>,
}

impl Panel for Map {
    fn new(mtm: MainThreadMarker) -> Self {
        let view = MapView::new(mtm);
        let (panel, _) = glass_panel(mtm, &view, Glass::Flyout { radius: 14.0 });
        panel.setHasShadow(true);
        panel.setIgnoresMouseEvents(true);
        Self { panel, view }
    }

    fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }
}

impl Map {
    /// Shows the map above the middle of a bar, in AppKit screen coordinates.
    pub fn show(&self, look: Look, bar: NSRect) {
        let (scale, all) = fit(&look.displays);
        let w = all.w * scale + 2.0 * PAD;
        let h = all.h * scale + 2.0 * PAD + 2.0 * LINE - 4.0;
        self.view.ivars().replace(look);
        self.view.setNeedsDisplay(true);
        let x = (bar.origin.x + (bar.size.width - w) / 2.0).round();
        let y = bar.origin.y + bar.size.height + GAP;
        self.panel.setFrame_display(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)), true);
        self.panel.invalidateShadow();
        self.panel.orderFrontRegardless();
    }

    pub fn hide(&self) {
        self.panel.orderOut(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_monitors_fit_the_map() {
        let (scale, all) =
            fit(&[Rect::new(0.0, 0.0, 1920.0, 1080.0), Rect::new(-1920.0, 200.0, 1920.0, 1080.0)]);
        assert_eq!(all, Rect::new(-1920.0, 0.0, 3840.0, 1280.0));
        assert!(all.w * scale <= MAP.0 && all.h * scale <= MAP.1);
    }
}
