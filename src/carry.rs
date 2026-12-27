//! Moving windows to another monitor: by dragging or throwing an icon there, or
//! all of them at once.

use std::time::{Duration, Instant};

use objc2_app_kit::NSWorkspace;
use objc2_foundation::NSPoint;

use crate::app::{self, Controller, later};
use crate::geometry::Rect;
use crate::layout::{Item, display_of};
use crate::model::{Display, DisplayId, Window};
use crate::platform::ax;
use crate::platform::worker::Move;

/// An icon in the air.
struct Throw {
    item: Item,
    /// From one monitor to the other.
    between: (DisplayId, DisplayId),
    /// From one point to the other.
    path: ((f64, f64), (f64, f64)),
    start: Instant,
}

impl Throw {
    /// Where it is after a share of the flight. It slows down, and flies in an arc.
    fn at(&self, share: f64) -> (f64, f64) {
        const ARC: f64 = 70.0;
        let ((x, y), (to_x, to_y)) = self.path;
        let way = 1.0 - (1.0 - share).powi(2);
        let rise = ARC * 4.0 * share * (1.0 - share);
        (x + (to_x - x) * way, y + (to_y - y) * way + rise)
    }
}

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

/// Where the pointer was, and when. In AppKit screen coordinates.
pub type Trail = Vec<(Instant, NSPoint)>;

/// Only the last moments before an icon is let go matter for a throw.
const MOMENT: Duration = Duration::from_millis(90);
/// A throw is at least this fast, in points per second.
const FAST: f64 = 1100.0;
const FLIGHT: Duration = Duration::from_millis(380);
/// How far into the other monitor an icon flies.
const DEPTH: f64 = 420.0;

/// How fast the pointer was going, in points per second.
fn velocity(trail: &Trail, now: Instant) -> (f64, f64) {
    let mut recent = trail.iter().filter(|(t, _)| now - *t <= MOMENT);
    let (Some((start, a)), Some((_, b))) = (recent.next(), recent.next_back()) else {
        return (0.0, 0.0);
    };
    // Time that the pointer rested at the end counts, too.
    let seconds = (now - *start).as_secs_f64().max(0.01);
    ((b.x - a.x) / seconds, (b.y - a.y) / seconds)
}

/// The monitor that something thrown from `at` reaches first, and where it lands.
fn target(
    at: (f64, f64),
    (vx, vy): (f64, f64),
    monitors: &[(DisplayId, Rect)],
) -> Option<(DisplayId, (f64, f64))> {
    let speed = vx.hypot(vy);
    if speed < FAST {
        return None;
    }
    let (dx, dy) = (vx / speed, vy / speed);
    // When the line is between two edges, as distances from the start.
    let within = |start: f64, direction: f64, low: f64, high: f64| {
        if direction.abs() < 1e-9 {
            let inside = start >= low && start <= high;
            return if inside { (f64::MIN, f64::MAX) } else { (f64::MAX, f64::MIN) };
        }
        let (a, b) = ((low - start) / direction, (high - start) / direction);
        (a.min(b), a.max(b))
    };
    monitors
        .iter()
        .filter_map(|(id, r)| {
            let (x, y) = (within(at.0, dx, r.x, r.right()), within(at.1, dy, r.y, r.bottom()));
            let (enter, leave) = (x.0.max(y.0).max(0.0), x.1.min(y.1));
            (enter < leave).then_some((*id, enter, leave))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, enter, leave)| {
            let distance = enter + DEPTH.min((leave - enter) / 2.0);
            (id, (at.0 + dx * distance, at.1 + dy * distance))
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

    /// An icon is being dragged outside of its bar or over other icons. `at` is in
    /// AppKit screen coordinates. `mate` is the button that it would be paired with.
    pub fn carry(
        &self,
        from: DisplayId,
        item: &Item,
        at: NSPoint,
        mate: Option<&(DisplayId, Item)>,
    ) {
        self.close_flyout();
        self.flight.set(self.flight.get() + 1);
        {
            let now = Instant::now();
            let mut trail = self.trail.borrow_mut();
            trail.retain(|(t, _)| now - *t <= MOMENT);
            trail.push((now, at));
        }
        let size = self.config.borrow().icon_size;
        if mate.is_some() {
            // Out of the way, so that the other icon can be seen.
            let aside = NSPoint::new(at.x, at.y + size * 0.7);
            self.ghost.get().show(item, aside, size * 0.8);
        } else {
            self.ghost.get().show(item, at, size * 1.3);
        }
        let target = self.display_at(at).filter(|d| *d != from && mate.is_none());
        for bar in self.bars() {
            bar.view.set_target(Some(bar.display) == target);
            let mate = mate.filter(|(display, _)| *display == bar.display);
            bar.view.set_mate(mate.map(|(_, item)| item.id.as_str()));
        }
    }

    pub fn stop_carrying(&self) {
        self.trail.borrow_mut().clear();
        if let Some(ghost) = self.ghost.existing() {
            ghost.hide();
        }
        for bar in self.bars() {
            bar.view.set_target(false);
            bar.view.set_mate(None);
        }
    }

    /// The icon was let go. Returns whether that was over another monitor, or on
    /// the way there.
    pub fn drop_carried(&self, from: DisplayId, item: &Item, at: NSPoint) -> bool {
        let speed = velocity(&self.trail.borrow(), Instant::now());
        self.stop_carrying();
        match self.display_at(at) {
            Some(to) if to != from => {
                self.move_windows(&item.windows, from, to);
                return true;
            }
            _ => {}
        }
        if !self.config.borrow().throwing || !self.can_carry(item) {
            return false;
        }
        let monitors: Vec<(DisplayId, Rect)> = self
            .others(from)
            .iter()
            .map(|d| {
                let r = self.appkit_rect(&d.bounds);
                (d.id, Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height))
            })
            .collect();
        let Some((to, (x, y))) = target((at.x, at.y), speed, &monitors) else { return false };
        if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
            self.move_windows(&item.windows, from, to);
            return true;
        }
        for bar in self.bars() {
            bar.view.set_target(bar.display == to);
        }
        let flight = self.flight.get() + 1;
        self.flight.set(flight);
        let throw = Throw {
            item: item.clone(),
            between: (from, to),
            path: ((at.x, at.y), (x, y)),
            start: Instant::now(),
        };
        self.fly(flight, throw);
        true
    }

    /// Shows the icon on its way, one frame after the other. The windows follow
    /// when it has landed.
    fn fly(&self, flight: u64, throw: Throw) {
        let share = throw.start.elapsed().as_secs_f64() / FLIGHT.as_secs_f64();
        let newer = self.flight.get() != flight;
        if share >= 1.0 || newer {
            if !newer {
                self.stop_carrying();
            }
            self.move_windows(&throw.item.windows, throw.between.0, throw.between.1);
            return;
        }
        let (x, y) = throw.at(share);
        let size = self.config.borrow().icon_size * 1.3;
        self.ghost.get().show(&throw.item, NSPoint::new(x, y), size);
        later(Duration::from_millis(16), move |app| app.fly(flight, throw));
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
    fn a_fast_throw_reaches_the_monitor_it_is_aimed_at() {
        let monitors = [
            (2, Rect::new(1920.0, 0.0, 1920.0, 1080.0)),
            (3, Rect::new(3840.0, 0.0, 800.0, 600.0)),
        ];
        let from = (900.0, 100.0);
        let (id, (x, y)) = target(from, (2000.0, 300.0), &monitors).unwrap();
        assert_eq!(id, 2, "the nearer one");
        assert!(monitors[0].1.contains(x, y), "{x} {y}");
        assert_eq!(target(from, (500.0, 0.0), &monitors), None, "too slow");
        assert_eq!(target(from, (-2000.0, 0.0), &monitors), None, "the wrong way");
        assert_eq!(target(from, (0.0, 3000.0), &monitors), None, "past it");
    }

    #[test]
    fn only_the_last_moment_counts_as_a_throw() {
        let start = Instant::now();
        let at = |ms, x| (start + Duration::from_millis(ms), NSPoint::new(x, 0.0));
        let trail = vec![at(0, 0.0), at(200, 0.0), at(240, 80.0), at(280, 160.0)];
        let (vx, _) = velocity(&trail, start + Duration::from_millis(280));
        assert!((vx - 2000.0).abs() < 1.0, "{vx}");
        assert_eq!(velocity(&trail, start + Duration::from_millis(900)), (0.0, 0.0));
    }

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
