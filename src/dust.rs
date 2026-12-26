//! Dust: icons of apps that nobody uses fade, and a sweep quits those apps.
//!
//! Time only passes while someone is at the computer. Otherwise everything
//! would be dusty after lunch, and all the more after a night.

use std::collections::HashMap;

use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication};
use objc2_foundation::{NSString, ns_string};

use crate::app::{self, Controller};
use crate::model::{App, Pid};

/// Nobody is there after this many seconds without any input.
pub const AWAY: f64 = 300.0;

#[derive(Default)]
pub struct Dust {
    /// Seconds that someone has been there.
    clock: f64,
    /// When each app was last in front, by its key.
    used: HashMap<String, f64>,
}

impl Dust {
    /// Notes who is running and who is in front, `seconds` after the last time.
    pub fn pass(&mut self, seconds: f64, apps: &[App], frontmost: Option<Pid>) {
        self.clock += seconds;
        self.used.retain(|key, _| apps.iter().any(|a| a.key == *key));
        for app in apps {
            let used = self.used.entry(app.key.clone()).or_insert(self.clock);
            if frontmost == Some(app.pid) {
                *used = self.clock;
            }
        }
    }

    /// From 0 for clean to 1 for an app that was not used for `hours`. The first
    /// quarter of that time leaves no trace. Comes in steps, so that icons are
    /// not redrawn all the time. No `hours` means no dust.
    pub fn on(&self, key: &str, hours: f64) -> f64 {
        const STEPS: f64 = 20.0;
        let Some(used) = self.used.get(key).filter(|_| hours > 0.0) else { return 0.0 };
        let full = hours * 3600.0;
        let start = full / 4.0;
        let share = ((self.clock - used - start) / (full - start)).clamp(0.0, 1.0);
        (share * STEPS).floor() / STEPS
    }
}

impl Controller {
    /// The apps that a sweep would quit, by key and name.
    pub fn unused_apps(&self) -> Vec<(String, String)> {
        let snapshot = self.snapshot.borrow().clone();
        let hours = self.config.borrow().dust_hours;
        let mut out: Vec<(String, String)> = vec![];
        for app in &snapshot.apps {
            let quits = app.key != "com.apple.finder" && !self.is_watching_app(&app.key);
            let listed = out.iter().any(|(key, _)| *key == app.key);
            if quits && !listed && self.dust.borrow().on(&app.key, hours) >= 1.0 {
                out.push((app.key.clone(), app.name.clone()));
            }
        }
        out
    }

    /// Asks, then quits the unused apps. They can still ask about unsaved work.
    pub fn sweep(&self) {
        let unused = self.unused_apps();
        if unused.is_empty() {
            return;
        }
        let names: Vec<&str> = unused.iter().map(|(_, name)| name.as_str()).collect();
        let hours = self.config.borrow().dust_hours;
        let alert = NSAlert::new(self.mtm);
        let title = match names.as_slice() {
            [name] => format!("Quit {name}?"),
            _ => format!("Quit {} unused apps?", names.len()),
        };
        let detail = format!(
            "{}\n\nNot used in the last {hours:.0} hours that you were at this Mac. \
             Apps with unsaved work will ask you first.",
            names.join(", ")
        );
        alert.setMessageText(&NSString::from_str(&title));
        alert.setInformativeText(&NSString::from_str(&detail));
        alert.addButtonWithTitle(ns_string!("Quit"));
        alert.addButtonWithTitle(ns_string!("Cancel"));
        NSApplication::sharedApplication(self.mtm).activate();
        if alert.runModal() != NSAlertFirstButtonReturn {
            return;
        }
        let snapshot = self.snapshot.borrow().clone();
        for app in snapshot.apps.iter().filter(|a| unused.iter().any(|(key, _)| *key == a.key)) {
            if let Some(app) = app::running(app.pid) {
                app.terminate();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(pid: Pid, key: &str) -> App {
        App { pid, key: key.into(), name: key.into(), path: None, hidden: false, launching: false }
    }

    #[test]
    fn dust_settles_on_what_is_not_used() {
        let mut d = Dust::default();
        let apps = [app(1, "used"), app(2, "idle")];
        d.pass(0.5, &apps, Some(1));
        d.pass(3600.0, &apps, Some(1));
        assert_eq!(d.on("idle", 4.0), 0.0, "the first hour of four does not show");
        d.pass(1.5 * 3600.0, &apps, Some(1));
        assert_eq!(d.on("idle", 4.0), 0.5);
        d.pass(9.0 * 3600.0, &apps, Some(1));
        assert_eq!((d.on("used", 4.0), d.on("idle", 4.0)), (0.0, 1.0));
        assert_eq!(d.on("idle", 0.0), 0.0, "turned off");
        d.pass(0.5, &apps, Some(2));
        assert_eq!(d.on("idle", 4.0), 0.0, "using it wipes it clean");
    }

    #[test]
    fn a_new_or_restarted_app_is_clean() {
        let mut d = Dust::default();
        d.pass(0.5, &[app(1, "a")], None);
        d.pass(90000.0, &[app(2, "b")], None);
        assert_eq!(d.on("b", 4.0), 0.0);
        d.pass(0.5, &[app(3, "a")], None);
        assert_eq!(d.on("a", 4.0), 0.0);
        assert_eq!(d.on("never seen", 4.0), 0.0);
    }
}
