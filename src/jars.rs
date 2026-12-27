//! Jars: a group of windows that goes away together, into one icon, and comes
//! back to where it was. Jars are kept in the settings, so they survive a restart.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSButton, NSControlStateValueOn,
    NSScrollView, NSTextField, NSView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, ns_string};
use serde::{Deserialize, Serialize};

use crate::app::{self, Controller, later, shorten};
use crate::geometry::Rect;
use crate::layout::{Item, display_of};
use crate::model::{Display, DisplayId, Pid, Snapshot, Window, WindowId};
use crate::platform::ax;
use crate::platform::worker::{Move, WindowAction};
use crate::ui::menu::{Action, Entry};

/// A window in a jar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    /// The app, by its key.
    pub key: String,
    pub name: String,
    pub path: Option<String>,
    pub title: Option<String>,
    pub pid: Pid,
    pub window: WindowId,
    pub frame: Rect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Jar {
    pub id: u64,
    pub name: String,
    /// The windows are out.
    pub open: bool,
    #[serde(default)]
    pub windows: Vec<Stored>,
}

impl Stored {
    fn new(window: &Window, snapshot: &Snapshot) -> Option<Self> {
        let app = snapshot.apps.iter().find(|a| a.pid == window.pid)?;
        Some(Self {
            key: app.key.clone(),
            name: app.name.clone(),
            path: app.path.clone(),
            title: window.title.clone(),
            pid: window.pid,
            window: window.id,
            frame: window.bounds,
        })
    }

    fn is(&self, window: &Window) -> bool {
        self.window == window.id && self.pid == window.pid
    }

    fn update(&mut self, window: &Window) {
        (self.pid, self.window) = (window.pid, window.id);
        self.frame = window.bounds;
        if window.title.is_some() {
            self.title.clone_from(&window.title);
        }
    }

    /// The window as it was last seen.
    fn window(&self) -> Window {
        Window {
            id: self.window,
            pid: self.pid,
            title: self.title.clone(),
            bounds: self.frame,
            minimized: false,
            on_screen: false,
            tabs: 0,
        }
    }

    fn label(&self) -> String {
        match &self.title {
            Some(title) => shorten(&format!("{} — {title}", self.name), 60),
            None => self.name.clone(),
        }
    }
}

/// Finds the window of each entry. Windows have other numbers after their app was
/// opened again, but often the same title.
fn find(stored: &[Stored], snapshot: &Snapshot) -> Vec<Option<Window>> {
    let mut found: Vec<Option<Window>> = stored
        .iter()
        .map(|s| {
            let window = snapshot.windows.iter().find(|w| s.is(w)).cloned();
            // Its app may just be too busy to tell.
            let there = snapshot.surfaces.contains(&s.window);
            let window = window.or_else(|| there.then(|| s.window()))?;
            is_of(&window, &s.key, snapshot).then_some(window)
        })
        .collect();
    for (i, s) in stored.iter().enumerate().filter(|(_, s)| s.title.is_some()) {
        if found[i].is_none() {
            found[i] = snapshot
                .windows
                .iter()
                .filter(|w| w.title == s.title && is_of(w, &s.key, snapshot))
                .find(|w| !found.iter().flatten().any(|f| f.id == w.id))
                .cloned();
        }
    }
    found
}

fn is_of(window: &Window, key: &str, snapshot: &Snapshot) -> bool {
    snapshot.apps.iter().any(|a| a.pid == window.pid && a.key == key)
}

fn is_running(key: &str, snapshot: &Snapshot) -> bool {
    snapshot.apps.iter().any(|a| a.key == key)
}

/// Where a window can come back to. Its monitor may be gone.
fn reachable(frame: Rect, displays: &[Display]) -> Rect {
    if displays.iter().any(|d| d.bounds.overlap_area(&frame) > 0.0) {
        return frame;
    }
    let Some(primary) = displays.first().map(|d| d.bounds) else { return frame };
    let (w, h) = (frame.w.min(primary.w), frame.h.min(primary.h));
    Rect::new(primary.x + (primary.w - w) / 2.0, primary.y + (primary.h - h) / 2.0, w, h)
}

/// The windows that only the jars show.
pub fn put_away(jars: &[Jar], snapshot: &Snapshot) -> HashSet<WindowId> {
    let away = |w: &&Window| {
        let mut stored = jars.iter().filter(|j| !j.open).flat_map(|j| &j.windows);
        // After a restart of the Mac the numbers can belong to other windows.
        stored.any(|s| s.is(w) && is_of(w, &s.key, snapshot))
    };
    snapshot.windows.iter().filter(away).map(|w| w.id).collect()
}

/// The buttons for the jars.
pub fn items(jars: &[Jar]) -> Vec<Item> {
    let item = |jar: &Jar| {
        let mut apps: Vec<String> = vec![];
        for path in jar.windows.iter().filter_map(|s| s.path.as_ref()) {
            if !apps.contains(path) {
                apps.push(path.clone());
            }
        }
        let windows = match jar.windows.len() {
            1 => "1 window".to_owned(),
            n => format!("{n} windows"),
        };
        Item::jar(jar.id, jar.open, &format!("{} ({windows})", jar.name), apps)
    };
    jars.iter().map(item).collect()
}

/// A window that should come back once its app has opened it again.
pub struct Awaited {
    jar: u64,
    stored: Stored,
    /// Windows that were there before.
    known: HashSet<WindowId>,
    since: Instant,
    /// When the app first had a window that could be the one.
    candidate: Option<Instant>,
    /// The one that it is, and how often it was asked to go to its place.
    window: Option<(WindowId, u32)>,
}

impl Awaited {
    fn new(jar: u64, stored: Stored, known: HashSet<WindowId>, now: Instant) -> Self {
        Self { jar, stored, known, since: now, candidate: None, window: None }
    }

    /// The window that still has to move, if it is known already. Apps that have just
    /// started may not listen yet, so they are asked a few times.
    fn misplaced(&mut self, snapshot: &Snapshot, displays: &[Display]) -> Option<Move> {
        let (id, _) = self.window?;
        let window = snapshot.windows.iter().find(|w| w.id == id)?;
        let frame = reachable(self.stored.frame, displays);
        if self.is_done(snapshot, displays) {
            return None;
        }
        self.window = self.window.map(|(id, tries)| (id, tries + 1));
        Some(Move { pid: window.pid, window: id, frame, minimized: false })
    }

    fn is_done(&self, snapshot: &Snapshot, displays: &[Display]) -> bool {
        let Some((id, tries)) = self.window else { return false };
        let frame = reachable(self.stored.frame, displays);
        // Not all windows can have every size, so only the corner counts.
        let near =
            |w: &Window| (w.bounds.x - frame.x).abs() < 2.0 && (w.bounds.y - frame.y).abs() < 2.0;
        tries >= TRIES || snapshot.windows.iter().any(|w| w.id == id && near(w))
    }
}

/// Apps have this long to open their windows.
const PATIENCE: Duration = Duration::from_secs(45);
/// If no window with the right title comes, another one is taken after this long.
const SETTLED: Duration = Duration::from_secs(3);
const TRIES: u32 = 8;

/// Picks the windows that have come back, by their place in the list.
fn arrivals(awaited: &mut [Awaited], snapshot: &Snapshot, now: Instant) -> Vec<(usize, Window)> {
    let mut out: Vec<(usize, Window)> = vec![];
    for by_title in [true, false] {
        for (i, a) in awaited.iter_mut().enumerate() {
            if a.window.is_some() || out.iter().any(|(j, _)| *j == i) {
                continue;
            }
            let new = snapshot.windows.iter().filter(|w| {
                !a.known.contains(&w.id)
                    && is_of(w, &a.stored.key, snapshot)
                    && !out.iter().any(|(_, o)| o.id == w.id)
            });
            let mut new = new.peekable();
            if new.peek().is_some() {
                a.candidate.get_or_insert(now);
            }
            let window = if by_title {
                new.find(|w| w.title.is_some() && w.title == a.stored.title)
            } else {
                new.next().filter(|_| a.candidate.is_some_and(|t| now - t >= SETTLED))
            };
            if let Some(window) = window {
                out.push((i, window.clone()));
            }
        }
    }
    out
}

impl Controller {
    fn jar(&self, id: u64) -> Option<Jar> {
        self.config.borrow().jars.iter().find(|j| j.id == id).cloned()
    }

    fn edit_jars(&self, change: impl FnOnce(&mut Vec<Jar>)) {
        change(&mut self.config.borrow_mut().jars);
        self.save();
        self.update_items();
    }

    /// Jars move windows, which needs the permission. Asks for it if necessary.
    fn may_use_jars(&self) -> bool {
        let trusted = ax::is_trusted();
        if !trusted {
            self.allow_accessibility();
        }
        trusted
    }

    pub fn toggle_jar(&self, id: u64) {
        if !self.may_use_jars() {
            return;
        }
        if self.jar(id).is_some_and(|j| j.open) { self.close_jar(id) } else { self.open_jar(id) }
    }

    /// Puts the windows back in, and remembers where they were.
    fn close_jar(&self, id: u64) {
        let Some(mut jar) = self.jar(id) else { return };
        // Those whose app is still starting stay in the jar.
        let (late, others) =
            self.awaited.take().into_iter().partition::<Vec<_>, _>(|a| a.jar == id);
        self.awaited.replace(others);
        let is_late = |s: &Stored| late.iter().any(|a| a.stored == *s);
        let snapshot = self.snapshot.borrow().clone();
        let mut minimize = vec![];
        let found = find(&jar.windows, &snapshot);
        let mut windows = vec![];
        for (mut stored, window) in jar.windows.into_iter().zip(found) {
            match window {
                Some(window) => {
                    stored.update(&window);
                    windows.push(stored);
                    minimize.push(window);
                }
                // Somebody has closed it.
                None if is_running(&stored.key, &snapshot) && !is_late(&stored) => {}
                None => windows.push(stored),
            }
        }
        // The one in front comes back last, and so in front.
        windows.sort_by_key(|s| snapshot.focused == Some(s.window));
        (jar.windows, jar.open) = (windows, false);
        self.edit_jars(|jars| replace(jars, jar));
        for window in minimize.iter().filter(|w| !w.minimized) {
            self.act(window, WindowAction::Minimize);
        }
    }

    /// Brings the windows back to where they were, and opens apps that were quit.
    fn open_jar(&self, id: u64) {
        let Some(mut jar) = self.jar(id) else { return };
        let snapshot = self.snapshot.borrow().clone();
        self.restore(&mut jar.windows, &snapshot);
        let gone: Vec<Stored> =
            jar.windows.iter().filter(|s| !is_running(&s.key, &snapshot)).cloned().collect();
        jar.open = true;
        self.edit_jars(|jars| replace(jars, jar));

        let known: HashSet<WindowId> = snapshot.windows.iter().map(|w| w.id).collect();
        let mut opened: Vec<&str> = vec![];
        for stored in &gone {
            if !opened.contains(&stored.key.as_str()) {
                opened.push(&stored.key);
                self.open(&stored.key, stored.path.as_deref());
            }
            let awaited = Awaited::new(id, stored.clone(), known.clone(), Instant::now());
            self.awaited.borrow_mut().push(awaited);
        }
        if !gone.is_empty() {
            later(Duration::from_secs(1), Controller::await_windows);
        }
    }

    /// Brings back those windows that still exist.
    fn restore(&self, windows: &mut [Stored], snapshot: &Snapshot) {
        let displays = app::displays(self.mtm);
        let mut moves = vec![];
        let mut last = None;
        let found = find(windows, snapshot);
        for (stored, window) in windows.iter_mut().zip(found) {
            let Some(window) = window else { continue };
            (stored.pid, stored.window) = (window.pid, window.id);
            let frame = reachable(stored.frame, &displays);
            moves.push(Move { pid: window.pid, window: window.id, frame, minimized: false });
            last = Some(window);
        }
        self.send_moves(moves);
        if let Some(window) = last {
            self.act(&window, WindowAction::Raise);
        }
    }

    /// Puts windows in place whose apps had to be opened again.
    fn await_windows(&self) {
        let now = Instant::now();
        let snapshot = self.snapshot.borrow().clone();
        let displays = app::displays(self.mtm);
        let mut back: Vec<(u64, Stored, Window)> = vec![];
        let moves: Vec<Move> = {
            let mut awaited = self.awaited.borrow_mut();
            for (i, window) in arrivals(&mut awaited, &snapshot, now) {
                awaited.iter_mut().for_each(|a| _ = a.known.insert(window.id));
                awaited[i].window = Some((window.id, 0));
                back.push((awaited[i].jar, awaited[i].stored.clone(), window));
            }
            awaited.retain(|a| now - a.since < PATIENCE && !a.is_done(&snapshot, &displays));
            awaited.iter_mut().filter_map(|a| a.misplaced(&snapshot, &displays)).collect()
        };
        if !moves.is_empty() {
            self.send_moves(moves);
        }
        if !back.is_empty() {
            self.edit_jars(|jars| {
                for (id, stored, window) in &back {
                    let jar = jars.iter_mut().find(|j| j.id == *id);
                    let entry = jar.and_then(|j| j.windows.iter_mut().find(|s| *s == stored));
                    if let Some(entry) = entry {
                        (entry.pid, entry.window) = (window.pid, window.id);
                    }
                }
            });
        }
        if !self.awaited.borrow().is_empty() {
            later(Duration::from_secs(1), Controller::await_windows);
        }
    }

    /// Adds windows to a jar. A window can only be in one of them.
    pub fn fill_jar(&self, id: u64, windows: &[Window]) {
        if !self.may_use_jars() {
            return;
        }
        let snapshot = self.snapshot.borrow().clone();
        let new: Vec<Stored> = windows.iter().filter_map(|w| Stored::new(w, &snapshot)).collect();
        self.edit_jars(|jars| add(jars, id, new));
        if self.jar(id).is_some_and(|j| !j.open) {
            for window in windows.iter().filter(|w| !w.minimized) {
                self.act(window, WindowAction::Minimize);
            }
        }
    }

    /// Takes one window out of a jar for good.
    pub fn take_out(&self, id: u64, window: WindowId) {
        let Some(mut jar) = self.jar(id) else { return };
        let Some(i) = jar.windows.iter().position(|s| s.window == window) else { return };
        let mut out = [jar.windows.remove(i)];
        if !jar.open {
            if !self.may_use_jars() {
                return;
            }
            let snapshot = self.snapshot.borrow().clone();
            self.restore(&mut out, &snapshot);
        }
        self.edit_jars(|jars| replace(jars, jar));
    }

    /// The windows come out, and the jar goes away.
    pub fn break_jar(&self, id: u64) {
        let Some(mut jar) = self.jar(id) else { return };
        if !jar.open && ax::is_trusted() {
            let snapshot = self.snapshot.borrow().clone();
            self.restore(&mut jar.windows, &snapshot);
        }
        self.awaited.borrow_mut().retain(|a| a.jar != id);
        self.edit_jars(|jars| jars.retain(|j| j.id != id));
    }

    pub fn rename_jar(&self, id: u64) {
        let Some(jar) = self.jar(id) else { return };
        let Some((name, _)) = self.ask("Rename the jar", "Rename", &jar.name, &[]) else { return };
        self.edit_jars(|jars| {
            if let Some(jar) = jars.iter_mut().find(|j| j.id == id) {
                jar.name = name;
            }
        });
    }

    /// Lets the user choose windows for a new jar. Those in `chosen` are checked
    /// already, or else those that can be seen on the monitor.
    pub fn new_jar(&self, display: DisplayId, chosen: &[Window]) {
        if !self.may_use_jars() {
            return;
        }
        let displays = app::displays(self.mtm);
        let snapshot = self.snapshot.borrow().clone();
        let away = put_away(&self.config.borrow().jars, &snapshot);
        let offered =
            |w: &&Window| !away.contains(&w.id) && snapshot.apps.iter().any(|a| a.pid == w.pid);
        let mut windows: Vec<Window> = snapshot.windows.iter().filter(offered).cloned().collect();
        let on = |w: &Window| display_of(&w.bounds, &displays);
        windows.sort_by_key(|w| (on(w) != Some(display), w.minimized));
        let rows: Vec<(String, bool)> = windows
            .iter()
            .filter_map(|w| {
                let checked = if chosen.is_empty() {
                    w.on_screen && on(w) == Some(display)
                } else {
                    chosen.iter().any(|c| c.id == w.id)
                };
                Some((Stored::new(w, &snapshot)?.label(), checked))
            })
            .collect();
        if rows.is_empty() {
            return;
        }
        let id = self.config.borrow().jars.iter().map(|j| j.id).max().unwrap_or(0) + 1;
        let title = "Put windows in a jar";
        let Some((name, checked)) = self.ask(title, "Put in Jar", &format!("Jar {id}"), &rows)
        else {
            return;
        };
        let mut picked: Vec<Window> =
            windows.into_iter().zip(checked).filter(|(_, c)| *c).map(|(w, _)| w).collect();
        if picked.is_empty() {
            return;
        }
        picked.sort_by_key(|w| snapshot.focused == Some(w.id));
        self.edit_jars(|jars| jars.push(Jar { id, name, open: false, windows: vec![] }));
        self.fill_jar(id, &picked);
    }

    /// Asks for a name, and which of the rows to take.
    fn ask(
        &self,
        title: &str,
        button: &str,
        name: &str,
        rows: &[(String, bool)],
    ) -> Option<(String, Vec<bool>)> {
        const WIDTH: f64 = 380.0;
        const ROW: f64 = 22.0;
        const FIELD: f64 = 24.0;
        const MOST: usize = 12;
        let mtm = self.mtm;
        let rect = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));

        let field = NSTextField::textFieldWithString(&NSString::from_str(name), mtm);
        let list = rows.len() as f64 * ROW;
        let shown = rows.len().min(MOST) as f64 * ROW;
        let space = if rows.is_empty() { 0.0 } else { 10.0 };
        let all =
            NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, WIDTH, FIELD + space + shown));
        field.setFrame(rect(0.0, shown + space, WIDTH, FIELD));
        all.addSubview(&field);

        let inside = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, WIDTH, list));
        let boxes: Vec<Retained<NSButton>> = rows
            .iter()
            .enumerate()
            .map(|(i, (label, checked))| {
                // SAFETY: without a target there is no action to get wrong.
                let button = unsafe {
                    NSButton::checkboxWithTitle_target_action(
                        &NSString::from_str(label),
                        None,
                        None,
                        mtm,
                    )
                };
                button.setState(isize::from(*checked));
                let y = list - (i + 1) as f64 * ROW;
                button.setFrame(rect(0.0, y, WIDTH - 16.0, ROW));
                inside.addSubview(&button);
                button
            })
            .collect();
        if !rows.is_empty() {
            let scroll =
                NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(0.0, 0.0, WIDTH, shown));
            scroll.setDrawsBackground(false);
            scroll.setHasVerticalScroller(rows.len() > MOST);
            scroll.setDocumentView(Some(&inside));
            inside.scrollPoint(NSPoint::new(0.0, list - shown));
            all.addSubview(&scroll);
        }

        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(title));
        if !rows.is_empty() {
            alert.setInformativeText(ns_string!(
                "They go away into one icon. Click it, and they come back to where they are now."
            ));
        }
        alert.addButtonWithTitle(&NSString::from_str(button));
        alert.addButtonWithTitle(ns_string!("Cancel"));
        alert.setAccessoryView(Some(&all));
        alert.window().setInitialFirstResponder(Some(&field));
        // As for the settings window.
        #[expect(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        if alert.runModal() != NSAlertFirstButtonReturn {
            return None;
        }
        let typed = field.stringValue().to_string();
        let typed = typed.trim();
        let name = if typed.is_empty() { name } else { typed };
        let checked = boxes.iter().map(|b| b.state() == NSControlStateValueOn).collect();
        Some((name.to_owned(), checked))
    }

    /// The menu of a jar.
    pub fn jar_menu(&self, id: u64) -> Vec<Entry> {
        let Some(jar) = self.jar(id) else { return vec![] };
        let toggle = if jar.open { "Put Everything Back In" } else { "Open Jar" };
        let mut out = vec![Entry::new(toggle, Action::ToggleJar(id))];
        let take = |s: &Stored| Entry::new(s.label(), Action::TakeOut(id, s.window));
        if !jar.windows.is_empty() {
            out.push(Entry::Submenu("Take Out".into(), jar.windows.iter().map(take).collect()));
        }
        out.push(Entry::new("Rename…", Action::RenameJar(id)));
        out.push(Entry::new("Break Jar", Action::BreakJar(id)));
        out
    }

    /// Offers to put windows in a jar.
    pub fn jar_entry(&self, windows: &[Window], display: DisplayId) -> Option<Entry> {
        let config = self.config.borrow();
        if !config.window_jars || windows.is_empty() {
            return None;
        }
        let fill = |j: &Jar| Entry::new(j.name.clone(), Action::FillJar(j.id, windows.to_vec()));
        let mut jars: Vec<Entry> = config.jars.iter().map(fill).collect();
        if !jars.is_empty() {
            jars.push(Entry::Separator);
        }
        jars.push(Entry::new("New Jar…", Action::NewJar(display, windows.to_vec())));
        Some(Entry::Submenu("Put in Jar".to_owned(), jars))
    }
}

fn replace(jars: &mut [Jar], jar: Jar) {
    if let Some(old) = jars.iter_mut().find(|j| j.id == jar.id) {
        *old = jar;
    }
}

fn add(jars: &mut [Jar], id: u64, new: Vec<Stored>) {
    let same = |a: &Stored, b: &Stored| (a.pid, a.window) == (b.pid, b.window);
    for jar in jars.iter_mut() {
        jar.windows.retain(|s| !new.iter().any(|n| same(s, n)));
    }
    if let Some(jar) = jars.iter_mut().find(|j| j.id == id) {
        jar.windows.extend(new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::App;

    fn window(id: WindowId, pid: Pid, title: &str) -> Window {
        Window {
            id,
            pid,
            title: (!title.is_empty()).then(|| title.to_owned()),
            bounds: Rect::new(f64::from(id), 0.0, 800.0, 600.0),
            minimized: false,
            on_screen: true,
            tabs: 0,
        }
    }

    fn snapshot(windows: &[Window]) -> Snapshot {
        let mut s = Snapshot { windows: windows.to_vec(), ..Default::default() };
        for w in windows {
            if !s.apps.iter().any(|a| a.pid == w.pid) {
                s.apps.push(App {
                    pid: w.pid,
                    // Processes 10 to 19 are one app, 20 to 29 another.
                    key: format!("app{}", w.pid / 10),
                    name: "App".into(),
                    path: Some(format!("/app{}", w.pid / 10)),
                    hidden: false,
                    launching: false,
                });
            }
        }
        s
    }

    fn store(windows: &[Window]) -> Vec<Stored> {
        let s = snapshot(windows);
        windows.iter().map(|w| Stored::new(w, &s).unwrap()).collect()
    }

    fn ids(found: &[Option<Window>]) -> Vec<Option<u32>> {
        found.iter().map(|w| w.as_ref().map(|w| w.id)).collect()
    }

    #[test]
    fn windows_are_found_by_number_and_then_by_title() {
        let stored = store(&[window(1, 10, "a"), window(2, 10, "b"), window(3, 20, "")]);
        let same = [window(1, 10, "renamed"), window(2, 10, "b"), window(3, 20, "")];
        assert_eq!(ids(&find(&stored, &snapshot(&same))), [Some(1), Some(2), Some(3)]);
        // The first app was opened again. The other app has a window called "a".
        let again = [window(7, 11, "b"), window(8, 11, "a"), window(9, 21, "a")];
        assert_eq!(ids(&find(&stored, &snapshot(&again))), [Some(8), Some(7), None]);
        // The same number for another app means nothing.
        assert_eq!(ids(&find(&stored[..1], &snapshot(&[window(1, 20, "a")]))), [None]);
        // It is not listed at the moment, but it was not closed either.
        let mut busy = snapshot(&[window(9, 10, "c")]);
        assert_eq!(ids(&find(&stored[..1], &busy)), [None]);
        busy.surfaces.insert(1);
        assert_eq!(ids(&find(&stored[..1], &busy)), [Some(1)]);
        // Two entries never share a window.
        let twins = store(&[window(1, 10, "a"), window(2, 10, "a")]);
        assert_eq!(ids(&find(&twins, &snapshot(&[window(5, 11, "a")]))), [Some(5), None]);
    }

    #[test]
    fn a_window_is_in_one_jar_only() {
        let jar = |id, windows| Jar { id, name: format!("{id}"), open: id == 2, windows };
        let (a, b) = (window(1, 10, "a"), window(2, 10, "b"));
        let mut jars = [jar(1, store(&[a.clone(), b])), jar(2, vec![])];
        add(&mut jars, 2, store(&[a]));
        assert_eq!(jars[0].windows.len(), 1);
        assert_eq!(jars[1].windows[0].window, 1);
        let same = snapshot(&[window(1, 10, "a"), window(2, 10, "b")]);
        assert_eq!(put_away(&jars, &same), HashSet::from([2]), "the second jar is open");
        let others = snapshot(&[window(1, 20, "a"), window(2, 20, "b")]);
        assert!(put_away(&jars, &others).is_empty(), "the numbers were given out again");
        let items = items(&jars);
        assert_eq!((items[0].name.as_str(), items[0].contents.len()), ("1 (1 window)", 1));
        assert_ne!(items[0].id, items[1].id);
    }

    #[test]
    fn reopened_windows_are_matched_by_title_and_otherwise_after_a_while() {
        let now = Instant::now();
        let wait = |stored: Stored| Awaited::new(1, stored, HashSet::from([1]), now);
        let mut awaited: Vec<_> =
            store(&[window(5, 10, "a"), window(6, 10, "b")]).into_iter().map(wait).collect();
        let old = window(1, 12, "a");
        assert!(arrivals(&mut awaited, &snapshot(std::slice::from_ref(&old)), now).is_empty());
        let s = snapshot(&[old, window(8, 12, "start page"), window(9, 12, "b")]);
        let got = |awaited: &mut [Awaited], at| -> Vec<(usize, u32)> {
            arrivals(awaited, &s, at).iter().map(|(i, w)| (*i, w.id)).collect()
        };
        assert_eq!(got(&mut awaited, now), [(1, 9)]);
        assert_eq!(got(&mut awaited, now + SETTLED), [(1, 9), (0, 8)]);
    }

    #[test]
    fn a_reopened_window_is_asked_until_it_is_in_place() {
        let [stored] = &store(&[window(5, 10, "a")])[..] else { panic!() };
        let mut a = Awaited::new(1, stored.clone(), HashSet::new(), Instant::now());
        let mut s = snapshot(&[window(300, 12, "a")]);
        let all = [Display {
            id: 1,
            name: String::new(),
            primary: true,
            bounds: Rect::new(0.0, 0.0, 1000.0, 800.0),
        }];
        assert_eq!(a.misplaced(&s, &all), None, "nobody knows yet which one it is");
        a.window = Some((300, 0));
        for _ in 0..2 {
            assert_eq!(a.misplaced(&s, &all).map(|m| (m.window, m.frame.x)), Some((300, 5.0)));
        }
        s.windows[0].bounds.x = 5.0;
        assert!(a.is_done(&s, &all) && a.misplaced(&s, &all).is_none());
        s.windows[0].bounds.x = 300.0;
        while a.misplaced(&s, &all).is_some() {}
        assert_eq!(a.window, Some((300, TRIES)), "it will not go there");
    }

    #[test]
    fn windows_of_a_missing_monitor_come_to_the_primary_one() {
        let primary = Display {
            id: 1,
            name: String::new(),
            primary: true,
            bounds: Rect::new(0.0, 0.0, 1000.0, 800.0),
        };
        let here = Rect::new(900.0, 0.0, 800.0, 600.0);
        assert_eq!(reachable(here, std::slice::from_ref(&primary)), here);
        let gone = Rect::new(3000.0, 0.0, 1200.0, 600.0);
        assert_eq!(reachable(gone, &[primary]), Rect::new(0.0, 100.0, 1000.0, 600.0));
    }
}
