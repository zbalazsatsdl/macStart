//! Moving windows to another monitor: by dragging an icon there, or all of
//! them at once.

use objc2_foundation::NSPoint;

use crate::app::{self, Controller};
use crate::geometry::Rect;
use crate::layout::{Item, display_of};
use crate::model::{Display, DisplayId, Window};
use crate::platform::ax;
use crate::platform::worker::Move;

/// The frame for a window that moves from one monitor's usable area to
/// another's.
///
/// Between areas of the same size it keeps its exact place. Otherwise it keeps
/// its size if it can, and its place in proportion. A window that filled the old
/// area fills the new one.
pub fn carried(window: &Rect, from: &Rect, to: &Rect) -> Rect {
    let (x, w) = along((window.x, window.w), (from.x, from.w), (to.x, to.w));
    let (y, h) = along((window.y, window.h), (from.y, from.h), (to.y, to.h));
    Rect::new(x, y, w, h)
}

/// The same for one axis. Every pair is a start and a length.
fn along((start, length): (f64, f64), from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
    const TOUCHES: f64 = 2.0;
    if from.1 == to.1 {
        return (start - from.0 + to.0, length);
    }
    if start <= from.0 + TOUCHES && start + length >= from.0 + from.1 - TOUCHES {
        return to;
    }
    let slack = from.1 - length;
    let share = if slack > 0.0 { ((start - from.0) / slack).clamp(0.0, 1.0) } else { 0.0 };
    let length = length.min(to.1);
    ((to.0 + share * (to.1 - length)).round(), length)
}

/// Where the windows of `from` go when they move to `to`.
fn moves<'a>(
    windows: impl Iterator<Item = &'a Window>,
    from: &Rect,
    to: &Rect,
) -> impl Iterator<Item = Move> {
    windows.map(|w| Move {
        pid: w.pid,
        window: w.id,
        frame: carried(&w.bounds, from, to),
        minimized: w.minimized,
    })
}

impl Controller {
    /// Whether an icon stands for something that can go to another monitor.
    pub fn can_carry(&self, item: &Item) -> bool {
        !item.windows.is_empty() && app::displays(self.mtm).len() > 1
    }

    /// The other monitors, seen from one of them.
    pub fn others(&self, than: DisplayId) -> Vec<Display> {
        app::displays(self.mtm).into_iter().filter(|d| d.id != than).collect()
    }

    /// An icon is being dragged outside of its bar. `at` is in AppKit screen
    /// coordinates.
    pub fn carry(&self, from: DisplayId, item: &Item, at: NSPoint) {
        self.close_flyout();
        self.ghost.get().show(item, at, self.config.borrow().icon_size * 1.3);
        let target = self.display_at(at).filter(|d| *d != from);
        for bar in self.bars() {
            bar.view.set_target(Some(bar.display) == target);
        }
    }

    pub fn stop_carrying(&self) {
        if let Some(ghost) = self.ghost.existing() {
            ghost.hide();
        }
        for bar in self.bars() {
            bar.view.set_target(false);
        }
    }

    /// The icon was let go. Returns whether that was over another monitor.
    pub fn drop_carried(&self, from: DisplayId, item: &Item, at: NSPoint) -> bool {
        self.stop_carrying();
        match self.display_at(at) {
            Some(to) if to != from => {
                self.move_windows(&item.windows, from, to);
                true
            }
            _ => false,
        }
    }

    pub fn move_windows(&self, windows: &[Window], from: DisplayId, to: DisplayId) {
        if let (Some(from), Some(to)) = (self.usable_area(from), self.usable_area(to)) {
            self.arrange(moves(windows.iter(), &from, &to).collect());
        }
    }

    /// Trades everything that is visible on two monitors.
    pub fn swap_windows(&self, a: DisplayId, b: DisplayId) {
        let (Some(area_a), Some(area_b)) = (self.usable_area(a), self.usable_area(b)) else {
            return;
        };
        let displays = app::displays(self.mtm);
        let snapshot = self.snapshot.borrow().clone();
        let on = |display| {
            let displays = &displays;
            snapshot
                .windows
                .iter()
                .filter(move |w| w.on_screen && display_of(&w.bounds, displays) == Some(display))
        };
        let there = moves(on(a), &area_a, &area_b);
        self.arrange(there.chain(moves(on(b), &area_b, &area_a)).collect());
    }

    /// Asks the worker to put windows somewhere. Needs Accessibility.
    pub fn arrange(&self, moves: Vec<Move>) {
        if ax::is_trusted() {
            self.send_moves(moves);
        } else {
            ax::request_trust();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Rect = Rect::new(0.0, 30.0, 1920.0, 980.0);

    #[test]
    fn equal_monitors_keep_windows_exactly_in_place() {
        let right = Rect { x: 1920.0, ..LEFT };
        for w in [
            Rect::new(100.5, 200.0, 800.0, 600.0),
            Rect::new(-300.0, 900.0, 800.0, 600.0), // partly off screen
            LEFT,
        ] {
            let moved = carried(&w, &LEFT, &right);
            assert_eq!(moved, Rect { x: w.x + 1920.0, ..w });
            assert_eq!(carried(&moved, &right, &LEFT), w, "and back");
        }
    }

    #[test]
    fn a_window_that_fills_the_screen_fills_the_other_one() {
        let small = Rect::new(-1440.0, 25.0, 1440.0, 800.0);
        assert_eq!(carried(&LEFT, &LEFT, &small), small);
        let half = Rect { w: 960.0, ..LEFT };
        assert_eq!(carried(&half, &LEFT, &small), Rect::new(-1440.0, 25.0, 960.0, 800.0));
    }

    #[test]
    fn other_sizes_keep_the_window_inside_and_in_proportion() {
        let small = Rect::new(-1440.0, 25.0, 1440.0, 800.0);
        let corner = Rect::new(1420.0, 510.0, 500.0, 500.0);
        let moved = carried(&corner, &LEFT, &small);
        assert_eq!((moved.right(), moved.bottom()), (small.right(), small.bottom()));
        assert_eq!((moved.w, moved.h), (500.0, 500.0));
        let wide = Rect::new(10.0, 40.0, 1800.0, 300.0);
        let moved = carried(&wide, &LEFT, &small);
        assert_eq!((moved.x, moved.w), (small.x, small.w));
    }
}
