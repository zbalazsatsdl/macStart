//! "Tell me when it's done": notices when something that was changing in a
//! window has stopped.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::app::{Controller, later};
use crate::layout::Item;
use crate::model::{App, Window, WindowId};
use crate::platform::thumbnails::{self, Shot};
use crate::slices::Region;

/// A small grayscale picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub width: usize,
    pub pixels: Vec<u8>,
}

impl Frame {
    fn same_size(&self, other: &Frame) -> bool {
        self.width == other.width && self.pixels.len() == other.pixels.len()
    }

    fn looks_like(&self, other: &Frame) -> bool {
        const NOISE: u8 = 16;
        let same = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= NOISE;
        self.same_size(other) && self.pixels.iter().zip(&other.pixels).all(same)
    }
}

/// Large enough to tell one digit from another.
const PICTURE: (f64, f64) = (800.0, 600.0);
/// A blinking cursor goes back and forth between two looks. Seeing one of the
/// last few looks again is not news.
const LOOKS: usize = 3;
/// How long to learn what a window looks like by itself: when it is new, was
/// resized, or lost or got the focus.
const LEARN: Duration = Duration::from_secs(3);
/// Without a picture for this long, the window could not be seen.
const BLIND: Duration = Duration::from_secs(4);

pub struct Watch {
    looks: VecDeque<Frame>,
    focused: bool,
    learn_until: Option<Instant>,
    /// Something has happened, so there is something to be done with.
    active: bool,
    last_change: Instant,
    last_look: Instant,
}

impl Watch {
    pub fn new(now: Instant) -> Self {
        Self {
            looks: VecDeque::new(),
            focused: false,
            learn_until: None,
            active: false,
            last_change: now,
            last_look: now,
        }
    }

    fn is_learning(&self) -> bool {
        self.learn_until.is_none_or(|t| self.last_look < t)
    }

    /// Takes in a new picture. Returns whether the window is done: it changed at
    /// some point, and has not for the time given by `quiet`.
    pub fn look(&mut self, frame: Frame, focused: bool, now: Instant, quiet: Duration) -> bool {
        let known_size = self.looks.back().is_some_and(|l| l.same_size(&frame));
        if !known_size || self.focused != focused {
            self.focused = focused;
            self.looks.clear();
            self.learn_until = Some(now + LEARN);
        }
        if now - self.last_look > BLIND {
            self.last_change = now;
        }
        self.last_look = now;

        let seen = self.looks.iter().position(|l| l.looks_like(&frame));
        if let Some(i) = seen {
            self.looks.remove(i);
        } else if self.looks.len() == LOOKS {
            self.looks.pop_front();
        }
        self.looks.push_back(frame);
        if self.is_learning() {
            self.last_change = now;
            return false;
        }
        if seen.is_none() {
            self.active = true;
            self.last_change = now;
        }
        self.active && now - self.last_change >= quiet
    }
}

/// A window, or a piece of it, that is being watched.
pub struct Watched {
    id: u64,
    pub window: Window,
    /// Which app it belongs to.
    pub key: String,
    /// The slice that is watched instead of the whole window.
    pub slice: Option<(u64, Region)>,
    watch: Watch,
    /// When a picture was asked for that has not arrived yet.
    asked: Option<Instant>,
    /// Since when the window has been missing.
    gone: Option<Instant>,
}

/// Something that is done and that nobody has looked at yet.
pub struct Done {
    pub window: WindowId,
    pub key: String,
    since: Instant,
}

/// Windows can go missing for a moment while their app is busy.
pub const GONE: Duration = Duration::from_secs(4);
/// The mark stays at least this long, even if the window is in front.
const SHOW: Duration = Duration::from_secs(4);

impl Controller {
    pub fn is_watching(&self, window: WindowId, slice: Option<u64>) -> bool {
        let watches = self.watches.borrow();
        watches.iter().any(|w| w.window.id == window && w.slice.map(|s| s.0) == slice)
    }

    /// Whether some window is so new to its watch that it needs more pictures.
    pub fn is_learning(&self) -> bool {
        self.watches.borrow().iter().any(|w| w.watch.is_learning())
    }

    /// Whether MacStart is still looking at something of this app.
    pub fn is_watching_app(&self, key: &str) -> bool {
        self.watches.borrow().iter().any(|w| w.key == key)
            || self.slices.borrow().iter().any(|s| s.key == key)
    }

    /// Starts or stops watching a window, or a slice of it.
    pub fn toggle_watch(&self, window: Window, slice: Option<(u64, Region)>) {
        if self.is_watching(window.id, slice.map(|s| s.0)) {
            self.watches.borrow_mut().retain(|w| w.window.id != window.id || w.slice != slice);
        } else {
            if !self.may_look() {
                return;
            }
            let Some(app) = self.app_of(&window) else { return };
            self.done.borrow_mut().retain(|d| d.window != window.id);
            self.watches.borrow_mut().push(Watched {
                id: self.next_id(),
                window,
                key: app.key,
                slice,
                watch: Watch::new(Instant::now()),
                asked: None,
                gone: None,
            });
        }
        self.keep_pulse();
        self.update_items();
    }

    /// Whether screen contents can be read. If not, asks for the permission.
    pub fn may_look(&self) -> bool {
        let allowed = thumbnails::is_allowed();
        if !allowed {
            thumbnails::request_access();
        }
        allowed
    }

    /// Takes the next pictures, and lets go of windows that are gone.
    pub fn tend_watches(&self, beat: u64) {
        let now = Instant::now();
        let snapshot = self.snapshot.borrow().clone();
        let mut shots = vec![];
        let mut closed: Vec<Done> = vec![];
        self.watches.borrow_mut().retain_mut(|w| {
            let Some(window) = snapshot.windows.iter().find(|x| x.id == w.window.id) else {
                let missing = now - *w.gone.get_or_insert(now);
                if missing < GONE {
                    return true;
                }
                // Windows that show progress close when they are done. But not
                // if the app quit, or the user was in the window and closed it.
                let quit = !snapshot.apps.iter().any(|a| a.pid == w.window.pid);
                if !quit && !w.watch.focused {
                    closed.push(Done { window: w.window.id, key: w.key.clone(), since: now });
                }
                return false;
            };
            w.gone = None;
            w.window = window.clone();
            let due = beat.is_multiple_of(2) || w.watch.is_learning();
            let waiting = w.asked.is_some_and(|t| now - t < BLIND);
            if due && !waiting && window.on_screen {
                w.asked = Some(now);
                let id = w.id;
                shots.push(Shot::new(
                    window.id,
                    w.slice.map(|(_, region)| region.within(window.bounds.w, window.bounds.h)),
                    PICTURE,
                    move |image| {
                        let frame = image.and_then(|i| i.gray());
                        // The pictures are taken on other threads.
                        later(Duration::ZERO, move |app| app.looked(id, frame));
                    },
                ));
            }
            true
        });
        thumbnails::capture(shots);

        let focused = snapshot.focused;
        let before = self.done.borrow().len();
        self.done.borrow_mut().retain(|d| {
            // If the window is gone, its app has to do.
            let gone = !snapshot.windows.iter().any(|w| w.id == d.window);
            let in_front = |a: &App| a.key == d.key && snapshot.frontmost == Some(a.pid);
            let seen = focused == Some(d.window) || (gone && snapshot.apps.iter().any(in_front));
            !(seen && now - d.since > SHOW) && snapshot.apps.iter().any(|a| a.key == d.key)
        });
        if !closed.is_empty() || self.done.borrow().len() != before {
            self.done.borrow_mut().extend(closed);
            self.update_items();
        }
    }

    fn looked(&self, id: u64, frame: Option<Frame>) {
        let now = Instant::now();
        let focused = self.snapshot.borrow().focused;
        let quiet = Duration::from_secs_f64(self.config.borrow().quiet_seconds);
        {
            let mut watches = self.watches.borrow_mut();
            let Some(i) = watches.iter().position(|w| w.id == id) else { return };
            let w = &mut watches[i];
            w.asked = None;
            let Some(frame) = frame else { return };
            if !w.watch.look(frame, focused == Some(w.window.id), now, quiet) {
                return;
            }
            let w = watches.remove(i);
            self.done.borrow_mut().push(Done { window: w.window.id, key: w.key, since: now });
        }
        self.update_items();
    }

    /// The user turned to what a button stands for, so its marks have served
    /// their purpose. The button of one window stands for that window, and the
    /// first one of an app also for those that have closed.
    pub fn acknowledge(&self, item: &Item) {
        let before = self.done.borrow().len();
        let snapshot = self.snapshot.borrow().clone();
        self.done.borrow_mut().retain(|d| {
            let gone = || !snapshot.windows.iter().any(|w| w.id == d.window);
            let here = item.label.is_none()
                || item.windows.iter().any(|w| w.id == d.window)
                || (!item.extra && gone());
            d.key != item.key || !here
        });
        if self.done.borrow().len() != before {
            self.update_items();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUIET: Duration = Duration::from_secs(10);

    /// A picture with a number in it.
    fn frame(n: u32) -> Frame {
        let pixels = (0..64).map(|i| if n >> (i % 32) & 1 == 1 { 200 } else { 20 }).collect();
        Frame { width: 8, pixels }
    }

    /// Shows one picture per second. Returns after how many it was done.
    fn run(w: &mut Watch, t: &mut Instant, looks: impl IntoIterator<Item = (u32, bool)>) -> usize {
        let mut count = 0;
        for (n, focused) in looks {
            count += 1;
            *t += Duration::from_secs(1);
            if w.look(frame(n), focused, *t, QUIET) {
                return count;
            }
        }
        usize::MAX
    }

    fn start() -> (Watch, Instant) {
        let t = Instant::now();
        (Watch::new(t), t)
    }

    #[test]
    fn done_once_the_changes_stop() {
        let (mut w, mut t) = start();
        assert_eq!(run(&mut w, &mut t, (0..60).map(|n| (n, false))), usize::MAX);
        assert_eq!(run(&mut w, &mut t, [(59, false); 30]), 10);
    }

    #[test]
    fn a_window_that_never_changes_is_not_done() {
        let (mut w, mut t) = start();
        assert_eq!(run(&mut w, &mut t, [(1, false); 300]), usize::MAX);
        // A silent job that prints one line at the end.
        assert_eq!(run(&mut w, &mut t, [(2, false); 30]), 11);
    }

    #[test]
    fn a_blinking_cursor_is_not_a_change() {
        let (mut w, mut t) = start();
        let blink = |i: u32| (i % 2, false);
        assert_eq!(run(&mut w, &mut t, (0..300).map(blink)), usize::MAX);
        assert_eq!(run(&mut w, &mut t, (10..40).map(|n| (n, false))), usize::MAX);
        let after = run(&mut w, &mut t, (0..60).map(|i| (100 + i % 2, false)));
        assert!((10..=12).contains(&after), "done while the cursor blinks: {after}");
    }

    #[test]
    fn switching_to_another_app_is_not_a_change() {
        let (mut w, mut t) = start();
        run(&mut w, &mut t, [(1, true); 20]);
        // The title bar turns gray.
        assert_eq!(run(&mut w, &mut t, [(2, false); 60]), usize::MAX);
        assert_eq!(run(&mut w, &mut t, [(1, true); 60]), usize::MAX);
    }

    #[test]
    fn time_does_not_count_while_the_window_cannot_be_seen() {
        let (mut w, mut t) = start();
        run(&mut w, &mut t, (0..20).map(|n| (n, false)));
        t += Duration::from_secs(600); // minimized
        assert_eq!(run(&mut w, &mut t, [(19, false); 5]), usize::MAX);
        assert_eq!(run(&mut w, &mut t, [(19, false); 30]), 6);
    }

    #[test]
    fn noise_is_not_a_change_but_a_single_digit_is() {
        let mut noisy = frame(7);
        noisy.pixels.iter_mut().for_each(|p| *p += 9);
        assert!(frame(7).looks_like(&noisy));
        assert!(!frame(7).looks_like(&frame(6)));
        assert!(!frame(7).looks_like(&Frame { width: 4, ..frame(7) }));
    }
}
