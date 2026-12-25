//! Going back to how the windows were arranged earlier, by scrolling over the
//! empty part of a bar.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant, SystemTime};

use crate::app::{self, Controller, later};
use crate::geometry::Rect;
use crate::model::{Display, DisplayId, Snapshot, WindowId};
use crate::platform::ax;
use crate::platform::worker::Move;
use crate::ui::map::{Look, Tile};

/// Where a window is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub frame: Rect,
    pub minimized: bool,
}

impl Spot {
    /// Apps may round the frames they are given.
    fn is_like(&self, other: &Spot) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() < 2.0;
        let (a, b) = (&self.frame, &other.frame);
        self.minimized == other.minimized
            && near(a.x, b.x)
            && near(a.y, b.y)
            && near(a.w, b.w)
            && near(a.h, b.h)
    }
}

pub type Arrangement = BTreeMap<WindowId, Spot>;

/// Whether no window that is in both has moved.
fn agree(a: &Arrangement, b: &Arrangement) -> bool {
    a.iter().all(|(id, spot)| b.get(id).is_none_or(|other| spot.is_like(other)))
}

/// Full-screen windows cannot be moved, so they are left out.
pub fn arrangement(snapshot: &Snapshot, displays: &[Display]) -> Arrangement {
    snapshot
        .windows
        .iter()
        .filter(|w| !displays.iter().any(|d| d.bounds == w.bounds))
        .map(|w| (w.id, Spot { frame: w.bounds, minimized: w.minimized }))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// When the windows were last like this.
    pub until: SystemTime,
    pub windows: Arrangement,
}

/// An arrangement counts once it has lasted this long. Whatever is shorter is
/// somebody still dragging.
pub const SETTLE: Duration = Duration::from_secs(2);
const CAPACITY: usize = 100;

/// The arrangements so far, oldest first.
#[derive(Default)]
pub struct History {
    steps: VecDeque<Step>,
    /// What may become the next step, and since when it has been there.
    candidate: Option<(Arrangement, Instant)>,
}

impl History {
    /// Notes how the windows are now. Windows that open or close do not make a
    /// new step, because there would be nothing to go back to.
    pub fn observe(&mut self, now: &Arrangement, instant: Instant, time: SystemTime) {
        if let Some(last) = self.steps.back_mut().filter(|s| agree(&s.windows, now)) {
            for (id, spot) in now {
                last.windows.entry(*id).or_insert(*spot);
            }
            last.until = time;
            self.candidate = None;
            return;
        }
        match &self.candidate {
            Some((windows, since)) if agree(windows, now) => {
                if instant - *since >= SETTLE {
                    self.commit(now, time);
                }
            }
            _ => {
                if let Some(last) = self.steps.back_mut().filter(|_| self.candidate.is_none()) {
                    last.until = time;
                }
                self.candidate = Some((now.clone(), instant));
            }
        }
    }

    /// Makes sure the last step is how the windows are now.
    pub fn commit(&mut self, now: &Arrangement, time: SystemTime) {
        self.candidate = None;
        if self.steps.back().is_some_and(|s| agree(&s.windows, now)) {
            return;
        }
        if self.steps.len() == CAPACITY {
            self.steps.pop_front();
        }
        self.steps.push_back(Step { until: time, windows: now.clone() });
    }

    /// What there is to go back to, starting with how the windows are now. Only
    /// has windows that still exist, and leaves out steps that would then make
    /// no difference.
    pub fn back_from(&self, now: &Arrangement, time: SystemTime) -> Vec<Step> {
        let mut out = vec![Step { until: time, windows: now.clone() }];
        for step in self.steps.iter().rev() {
            let windows: Arrangement = now
                .iter()
                .map(|(id, spot)| (*id, step.windows.get(id).copied().unwrap_or(*spot)))
                .collect();
            if !out.last().is_some_and(|newer| agree(&newer.windows, &windows)) {
                out.push(Step { until: step.until, windows });
            }
        }
        out
    }
}

/// "20 s ago", "5 min ago", "2 h 10 min ago".
pub fn ago(elapsed: Duration) -> String {
    match elapsed.as_secs() / 60 {
        0 => format!("{} s ago", elapsed.as_secs().max(1)),
        m @ 1..60 => format!("{m} min ago"),
        m if m % 60 == 0 => format!("{} h ago", m / 60),
        m => format!("{} h {} min ago", m / 60, m % 60),
    }
}

/// Windows move when scrolling pauses for this long.
const APPLY: Duration = Duration::from_millis(500);
/// The map goes away after this long.
const CLOSE: Duration = Duration::from_millis(2500);

/// Somebody is scrolling through the past.
pub struct Session {
    display: DisplayId,
    steps: Vec<Step>,
    index: usize,
    applied: usize,
    /// Goes up with each scroll, which cancels what was scheduled before.
    turn: u64,
}

impl Controller {
    /// Notes where the windows are, unless that is still being changed here.
    pub fn remember_windows(&self) {
        if self.rewind.borrow().is_none() {
            let now = arrangement(&self.snapshot.borrow(), &app::displays(self.mtm));
            self.history.borrow_mut().observe(&now, Instant::now(), SystemTime::now());
        }
    }

    /// Goes `back` in time, or forward if it is negative. The first call only
    /// shows the map, so nothing moves by accident.
    pub fn scroll_time(&self, display: DisplayId, back: isize) {
        self.close_flyout();
        let turn = {
            let mut rewind = self.rewind.borrow_mut();
            let session = match rewind.as_mut().filter(|s| s.display == display) {
                Some(session) => {
                    let last = session.steps.len() - 1;
                    session.index = session.index.saturating_add_signed(back).min(last);
                    session.turn += 1;
                    session
                }
                None => {
                    let now = arrangement(&self.snapshot.borrow(), &app::displays(self.mtm));
                    let time = SystemTime::now();
                    let mut history = self.history.borrow_mut();
                    history.commit(&now, time);
                    let steps = history.back_from(&now, time);
                    let turn = rewind.as_ref().map_or(0, |s| s.turn + 1);
                    rewind.insert(Session { display, steps, index: 0, applied: 0, turn })
                }
            };
            session.turn
        };
        self.show_map();
        let current =
            move |app: &Controller| app.rewind.borrow().as_ref().is_some_and(|s| s.turn == turn);
        later(APPLY, move |app| {
            if current(app) {
                app.apply_step();
            }
        });
        later(CLOSE, move |app| {
            if current(app) {
                app.rewind.take();
                app.map.get().hide();
            }
        });
    }

    fn show_map(&self) {
        let displays = app::displays(self.mtm);
        let snapshot = self.snapshot.borrow().clone();
        let (display, look) = {
            let rewind = self.rewind.borrow();
            let Some(session) = rewind.as_ref() else { return };
            let step = &session.steps[session.index];
            let tiles =
                step.windows.iter().filter(|(_, spot)| !spot.minimized).filter_map(|(id, spot)| {
                    let window = snapshot.windows.iter().find(|w| w.id == *id)?;
                    let path = snapshot.apps.iter().find(|a| a.pid == window.pid)?.path.clone();
                    let moved = session.steps[0].windows.get(id).is_some_and(|s| !s.is_like(spot));
                    // Windows in other Spaces would only be confusing.
                    (moved || window.on_screen).then_some(Tile { frame: spot.frame, path, moved })
                });
            let title = match (session.index, step.until.elapsed()) {
                (0, _) => "Now".to_owned(),
                (_, elapsed) => ago(elapsed.unwrap_or_default()),
            };
            let note = if !snapshot.ax_trusted {
                "Allow control of windows in the settings first".to_owned()
            } else if session.steps.len() == 1 {
                "No windows have moved yet".to_owned()
            } else {
                format!("{} of {}", session.index + 1, session.steps.len())
            };
            let look = Look {
                title,
                note,
                displays: displays.iter().map(|d| d.bounds).collect(),
                tiles: tiles.collect(),
            };
            (session.display, look)
        };
        if let Some(bar) = self.bar_rect(display) {
            self.map.get().show(look, bar);
        }
    }

    /// Moves the windows to where the map shows them.
    fn apply_step(&self) {
        let displays = app::displays(self.mtm);
        let snapshot = self.snapshot.borrow().clone();
        if !snapshot.ax_trusted {
            return;
        }
        let moves: Vec<Move> = {
            let mut rewind = self.rewind.borrow_mut();
            let Some(session) = rewind.as_mut().filter(|s| s.index != s.applied) else { return };
            session.applied = session.index;
            let now = arrangement(&snapshot, &displays);
            session.steps[session.index]
                .windows
                .iter()
                .filter(|(id, spot)| now.get(id).is_some_and(|s| !s.is_like(spot)))
                // Its monitor may be gone.
                .filter(|(_, s)| displays.iter().any(|d| d.bounds.overlap_area(&s.frame) > 0.0))
                .filter_map(|(id, spot)| {
                    let pid = snapshot.windows.iter().find(|w| w.id == *id)?.pid;
                    Some(Move { pid, window: *id, frame: spot.frame, minimized: spot.minimized })
                })
                .collect()
        };
        if ax::is_trusted() {
            self.send_moves(moves);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(windows: &[(WindowId, f64)]) -> Arrangement {
        let spot = |x| Spot { frame: Rect::new(x, 0.0, 500.0, 400.0), minimized: false };
        windows.iter().map(|(id, x)| (*id, spot(*x))).collect()
    }

    struct Clock(Instant, SystemTime);

    impl Clock {
        fn new() -> Self {
            Self(Instant::now(), SystemTime::UNIX_EPOCH)
        }

        /// Shows an arrangement twice a second for some time.
        fn hold(&mut self, h: &mut History, windows: &Arrangement, seconds: u32) {
            for _ in 0..=2 * seconds {
                h.observe(windows, self.0, self.1);
                self.0 += Duration::from_millis(500);
                self.1 += Duration::from_millis(500);
            }
        }
    }

    fn xs(steps: &[Step], id: WindowId) -> Vec<f64> {
        steps.iter().map(|s| s.windows[&id].frame.x).collect()
    }

    #[test]
    fn steps_go_back_from_now_and_skip_drags() {
        let (mut h, mut clock) = (History::default(), Clock::new());
        clock.hold(&mut h, &at(&[(1, 0.0)]), 3);
        for x in 1..50 {
            clock.hold(&mut h, &at(&[(1, 10.0 * f64::from(x))]), 0); // dragging
        }
        clock.hold(&mut h, &at(&[(1, 500.0)]), 3);
        clock.hold(&mut h, &at(&[(1, 900.0)]), 3);
        let steps = h.back_from(&at(&[(1, 900.0)]), clock.1);
        assert_eq!(xs(&steps, 1), [900.0, 500.0, 0.0]);
        assert_eq!(steps[2].until, SystemTime::UNIX_EPOCH + Duration::from_millis(3500));
    }

    #[test]
    fn a_step_lasts_until_the_change_even_if_nobody_looked_for_long() {
        let (mut h, clock) = (History::default(), Clock::new());
        let mut look = |seconds: u64, x| {
            let later = Duration::from_secs(seconds);
            h.observe(&at(&[(1, x)]), clock.0 + later, clock.1 + later);
        };
        look(0, 0.0);
        look(2, 0.0);
        // Nothing was announced for minutes, then the window moved.
        look(300, 70.0);
        look(302, 70.0);
        let steps = h.back_from(&at(&[(1, 70.0)]), clock.1 + Duration::from_secs(303));
        assert_eq!(xs(&steps, 1), [70.0, 0.0]);
        assert_eq!(steps[1].until, SystemTime::UNIX_EPOCH + Duration::from_secs(300));
    }

    #[test]
    fn opening_and_closing_windows_makes_no_steps() {
        let (mut h, mut clock) = (History::default(), Clock::new());
        clock.hold(&mut h, &at(&[(1, 0.0)]), 3);
        clock.hold(&mut h, &at(&[(1, 0.0), (2, 100.0)]), 3);
        clock.hold(&mut h, &at(&[(1, 0.0)]), 3);
        assert_eq!(h.back_from(&at(&[(1, 0.0)]), clock.1).len(), 1);
        // A window opened later is still remembered where it was.
        clock.hold(&mut h, &at(&[(1, 0.0), (2, 100.0)]), 3);
        clock.hold(&mut h, &at(&[(1, 0.0), (2, 700.0)]), 3);
        assert_eq!(xs(&h.back_from(&at(&[(1, 0.0), (2, 700.0)]), clock.1), 2), [700.0, 100.0]);
    }

    #[test]
    fn moves_of_closed_windows_are_skipped_and_new_windows_stay() {
        let (mut h, mut clock) = (History::default(), Clock::new());
        clock.hold(&mut h, &at(&[(1, 0.0), (2, 0.0)]), 3);
        clock.hold(&mut h, &at(&[(1, 0.0), (2, 50.0)]), 3);
        clock.hold(&mut h, &at(&[(1, 0.0), (2, 90.0)]), 3);
        let now = at(&[(1, 300.0), (3, 40.0)]);
        clock.hold(&mut h, &now, 3);
        let steps = h.back_from(&now, clock.1);
        assert_eq!(xs(&steps, 1), [300.0, 0.0]);
        assert_eq!(xs(&steps, 3), [40.0, 40.0]);
    }

    #[test]
    fn going_back_loses_nothing() {
        let (mut h, mut clock) = (History::default(), Clock::new());
        clock.hold(&mut h, &at(&[(1, 0.0)]), 3);
        clock.hold(&mut h, &at(&[(1, 500.0)]), 3);
        // The user went back to 0, so that is where the window is now.
        clock.hold(&mut h, &at(&[(1, 0.0)]), 3);
        assert_eq!(xs(&h.back_from(&at(&[(1, 0.0)]), clock.1), 1), [0.0, 500.0, 0.0]);
    }

    #[test]
    fn old_steps_are_dropped() {
        let mut h = History::default();
        for x in 0..250 {
            h.commit(&at(&[(1, 10.0 * f64::from(x))]), SystemTime::UNIX_EPOCH);
        }
        assert_eq!(h.steps.len(), CAPACITY);
        assert_eq!(h.steps[0].windows[&1].frame.x, 1500.0);
    }

    #[test]
    fn times_read_naturally() {
        let text = |minutes: u64| ago(Duration::from_secs(60 * minutes + 5));
        assert_eq!([text(0), text(7)], ["5 s ago", "7 min ago"]);
        assert_eq!([text(120), text(130)], ["2 h ago", "2 h 10 min ago"]);
    }
}
