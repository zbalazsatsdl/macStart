//! Apps that are starting. Their icons bounce, so that nobody clicks twice.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::app::{Controller, later};
use crate::model::Snapshot;

/// Some programs never say that they are ready.
const LONGEST: Duration = Duration::from_secs(20);

struct Launch {
    since: Instant,
    /// The app has a process by now.
    seen: bool,
}

/// By the key of the app.
#[derive(Default)]
pub struct Launches(HashMap<String, Launch>);

impl Launches {
    pub fn begin(&mut self, key: &str, now: Instant) {
        self.0.entry(key.to_owned()).or_insert(Launch { since: now, seen: false });
    }

    pub fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// Notices apps that something else is starting, and forgets those that are
    /// ready, have a window, are gone again, or take too long.
    fn follow(&mut self, before: &Snapshot, after: &Snapshot, now: Instant) {
        for app in after.apps.iter().filter(|a| a.launching && !before.apps.is_empty()) {
            if !before.apps.iter().any(|b| b.pid == app.pid) {
                self.begin(&app.key, now);
            }
        }
        self.0.retain(|key, launch| {
            let mut apps = after.apps.iter().filter(|a| a.key == *key).peekable();
            let gone = launch.seen && apps.peek().is_none();
            launch.seen |= apps.peek().is_some();
            let ready = apps.any(|a| !a.launching || after.windows.iter().any(|w| w.pid == a.pid));
            !gone && !ready && now - launch.since < LONGEST
        });
    }
}

impl Controller {
    /// The user has opened an app that is not running.
    pub fn launching(&self, key: &str) {
        self.launches.borrow_mut().begin(key, Instant::now());
        self.update_items();
        self.stop_waiting_later();
    }

    pub fn launch_failed(&self, key: &str) {
        self.launches.borrow_mut().0.remove(key);
        self.update_items();
    }

    pub fn follow_launches(&self, before: &Snapshot, after: &Snapshot) {
        let mut launches = self.launches.borrow_mut();
        let known = launches.0.len();
        launches.follow(before, after, Instant::now());
        if launches.0.len() > known {
            self.stop_waiting_later();
        }
    }

    fn stop_waiting_later(&self) {
        later(LONGEST + Duration::from_millis(100), |app| {
            let snapshot = app.snapshot.borrow().clone();
            app.follow_launches(&snapshot, &snapshot);
            app.update_items();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;
    use crate::model::{App, Window};

    fn apps(list: &[(i32, &str, bool)]) -> Snapshot {
        let app = |&(pid, key, launching): &(i32, &str, bool)| App {
            pid,
            key: key.into(),
            name: key.into(),
            path: None,
            hidden: false,
            launching,
        };
        Snapshot { apps: list.iter().map(app).collect(), ..Default::default() }
    }

    #[test]
    fn a_click_counts_until_the_app_is_ready() {
        let (mut l, now) = (Launches::default(), Instant::now());
        let (none, slow) = (apps(&[(1, "f", false)]), apps(&[(1, "f", false), (2, "a", true)]));
        l.begin("a", now);
        l.follow(&none, &none, now);
        assert!(l.has("a"), "it has no process yet");
        l.follow(&none, &slow, now);
        assert!(l.has("a") && !l.has("f"));
        l.follow(&slow, &apps(&[(1, "f", false), (2, "a", false)]), now);
        assert!(!l.has("a"));
    }

    #[test]
    fn a_window_a_crash_or_time_ends_it_too() {
        let now = Instant::now();
        let (none, slow) = (apps(&[(1, "f", false)]), apps(&[(1, "f", false), (2, "a", true)]));
        let started = || {
            let mut l = Launches::default();
            l.follow(&none, &slow, now);
            assert!(l.has("a"), "started by something else");
            l
        };
        let mut window = slow.clone();
        window.windows.push(Window {
            id: 1,
            pid: 2,
            title: None,
            bounds: Rect::default(),
            minimized: false,
            on_screen: true,
            tabs: 0,
        });
        for (after, at) in [(&window, now), (&none, now), (&slow, now + LONGEST)] {
            let mut l = started();
            l.follow(&slow, after, at);
            assert!(!l.has("a"));
        }
    }

    #[test]
    fn apps_that_were_there_first_do_not_bounce() {
        let mut l = Launches::default();
        l.follow(&Snapshot::default(), &apps(&[(2, "a", true)]), Instant::now());
        assert!(!l.has("a"));
    }
}
