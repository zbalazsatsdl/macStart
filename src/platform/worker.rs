//! The thread that watches windows and acts on them.
//!
//! Accessibility calls block until the other app answers, so none of them may
//! happen on the main thread. The main thread sends requests and gets back
//! complete snapshots.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use super::ax::{self, Element};
use super::events;
use super::tabs::Tabs;
use super::window_server::{self, Spaces};
use crate::geometry::Rect;
use crate::model::{
    App, AxWindow, Pid, RawWindow, ReservedStrip, Snapshot, Window, WindowId, frame_clear_of_bar,
    frame_following_bar, real_windows,
};

/// What only the main thread can find out.
#[derive(Clone, Debug, Default)]
pub struct Observation {
    pub apps: Vec<App>,
    pub frontmost: Option<Pid>,
    pub dock: Option<Pid>,
    /// Look at everything again, also at what seems unchanged.
    pub thorough: bool,
    /// Whether to count the tabs of windows.
    pub count_tabs: bool,
    /// Where windows must not extend. Empty to leave windows alone.
    pub reserved: Vec<ReservedStrip>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Raise,
    Minimize,
    Close,
}

/// Where a window should go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Move {
    pub pid: Pid,
    pub window: WindowId,
    pub frame: Rect,
    pub minimized: bool,
}

pub enum Request {
    Refresh(Observation),
    Arrange(Vec<Move>),
    /// Titles of these apps may have changed. Takes effect with the next refresh.
    Retitle(Vec<Pid>),
    Act {
        pid: Pid,
        window: WindowId,
        action: WindowAction,
    },
}

/// What the worker found out.
pub struct Report {
    pub snapshot: Snapshot,
    /// Windows have just changed, so it is worth looking again soon.
    pub settling: bool,
    /// A process that is not among the known apps has its first window. It may
    /// have become an app without anybody saying so.
    pub strangers: bool,
}

/// Starts the worker. `publish` runs on the worker thread.
pub fn spawn(publish: impl Fn(Report) + Send + 'static) -> Sender<Request> {
    let (tx, rx) = channel();
    thread::Builder::new()
        .name("windows".into())
        .spawn(move || run(&rx, publish))
        .expect("cannot start a thread");
    tx
}

fn run(rx: &Receiver<Request>, publish: impl Fn(Report)) {
    let mut worker = Worker::new();
    while let Ok(first) = rx.recv() {
        // If refreshes piled up while an app was slow, only the last matters.
        let mut latest = None;
        for request in std::iter::once(first).chain(rx.try_iter()) {
            match request {
                Request::Refresh(mut observation) => {
                    observation.thorough |= latest.is_some_and(|o: Observation| o.thorough);
                    latest = Some(observation);
                }
                Request::Act { pid, window, action } => worker.act(pid, window, action),
                Request::Arrange(moves) => moves.iter().for_each(|m| worker.arrange(m)),
                Request::Retitle(pids) => pids.into_iter().for_each(|pid| worker.retitle(pid)),
            }
        }
        if let Some(observation) = latest {
            let before = worker.strangers.clone();
            let snapshot = worker.snapshot(observation);
            let settling = worker.changed.elapsed() <= SETTLE;
            let strangers = !worker.strangers.is_subset(&before);
            publish(Report { snapshot, settling, strangers });
        }
    }
}

/// Only titles can change without the window server noticing. They are looked up
/// when the pointer comes to the bar, and while they label buttons the apps tell
/// about new ones, so this is just to be safe.
const REQUERY: Duration = Duration::from_secs(60);
const BADGES: Duration = Duration::from_secs(4);
/// After a change, ask again for this long: minimizing takes a moment.
const SETTLE: Duration = Duration::from_millis(1500);
/// An app that does not answer is asked again after this long, and then less often.
const RETRY: Duration = Duration::from_secs(1);
const BACK_OFF: Duration = Duration::from_secs(5);

struct AppState {
    signature: u64,
    changed: Instant,
    queried: Option<Instant>,
    retry_after: Option<Instant>,
    /// The app said that something has changed.
    stale: bool,
    /// The last answer, or `None` if there never was one.
    windows: Option<Vec<AxWindow>>,
}

impl AppState {
    /// Whether to ask the app now.
    fn is_due(&self, now: Instant, thorough: bool) -> bool {
        let asked = self.queried.is_some_and(|t| now - t < REQUERY);
        let fresh = !thorough && !self.stale && asked;
        let settled = now - self.changed > SETTLE;
        !(fresh && settled) && self.retry_after.is_none_or(|t| now >= t)
    }

    /// The app did not answer. The previous answer stays, as a busy app has not lost
    /// its windows, but it no longer counts as fresh.
    fn unanswered(&mut self, now: Instant) {
        let wait = if self.queried.take().is_some() { RETRY } else { BACK_OFF };
        self.retry_after = Some(now + wait);
    }

    /// Takes note of what was just done to a window. Many apps do not answer while
    /// their windows are on the way to the Dock or back.
    fn expect(&mut self, window: WindowId, minimized: bool) {
        let windows = self.windows.iter_mut().flatten();
        windows.filter(|w| w.id == window).for_each(|w| w.minimized = minimized);
    }
}

/// Remembers which frames were already corrected, so that an app which insists
/// on its size is asked once and not fought over it.
#[derive(Default)]
struct Corrections(HashMap<WindowId, Rect>);

impl Corrections {
    /// Returns `wanted` unless this window was already asked to leave `current`
    /// and has not moved since.
    fn due(&mut self, id: WindowId, current: &Rect, wanted: Option<Rect>) -> Option<Rect> {
        if wanted.is_none() {
            self.0.remove(&id);
            return None;
        }
        wanted.filter(|_| self.0.insert(id, *current) != Some(*current))
    }
}

pub struct Worker {
    spaces: Spaces,
    apps: HashMap<Pid, AppState>,
    /// Kept after a window leaves the visible Space, when Accessibility stops
    /// listing it but the element still works.
    elements: HashMap<WindowId, Element>,
    titles: HashMap<WindowId, String>,
    confirmed: HashSet<WindowId>,
    tabs: Tabs,
    badges: HashMap<String, String>,
    badges_read: Option<Instant>,
    corrections: Corrections,
    /// The strips that windows were last fitted to.
    fitted: Vec<ReservedStrip>,
    signatures: HashMap<Pid, u64>,
    /// When something about any window last changed.
    changed: Instant,
    /// The windows whose changes the window server announces.
    followed: Vec<WindowId>,
    /// Processes with windows that are not apps.
    strangers: HashSet<Pid>,
}

impl Worker {
    pub fn new() -> Self {
        Element::set_global_timeout(0.3);
        Self {
            spaces: Spaces::connect(),
            apps: HashMap::new(),
            elements: HashMap::new(),
            titles: HashMap::new(),
            confirmed: HashSet::new(),
            tabs: Tabs::default(),
            badges: HashMap::new(),
            badges_read: None,
            corrections: Corrections::default(),
            fitted: vec![],
            signatures: HashMap::new(),
            changed: Instant::now(),
            followed: vec![],
            strangers: HashSet::new(),
        }
    }

    /// Asks for announcements about these windows.
    fn follow(&mut self, raw: &[RawWindow]) {
        let mut ids: Vec<WindowId> = raw.iter().map(|w| w.id).collect();
        ids.sort_unstable();
        if ids != self.followed {
            events::follow(&ids);
            self.followed = ids;
        }
    }

    pub fn snapshot(&mut self, seen: Observation) -> Snapshot {
        let trusted = ax::is_trusted();
        let pids: HashSet<Pid> = seen.apps.iter().map(|a| a.pid).collect();
        let (raw, strangers) = window_server::windows(&pids, &self.spaces);
        self.strangers = strangers;
        let signatures = window_server::signatures(&raw);
        if signatures != self.signatures {
            self.changed = Instant::now();
        }
        self.follow(&raw);
        self.forget_all_but(&pids, &raw);
        if !(trusted && seen.count_tabs) {
            self.tabs.clear();
        }

        let mut windows = vec![];
        for app in &seen.apps {
            let signature = signatures.get(&app.pid).copied().unwrap_or(0);
            if trusted {
                self.query(app.pid, signature, seen.thorough);
            }
            let mine: Vec<RawWindow> = raw.iter().filter(|w| w.pid == app.pid).cloned().collect();
            let ax = self.apps.get(&app.pid).and_then(|s| s.windows.as_deref()).filter(|_| trusted);
            let first = windows.len();
            for mut w in real_windows(app, &mine, ax, &self.confirmed) {
                if w.on_screen {
                    self.confirmed.insert(w.id);
                }
                match &w.title {
                    Some(title) => _ = self.titles.insert(w.id, title.clone()),
                    None => w.title = self.titles.get(&w.id).cloned(),
                }
                windows.push(w);
            }
            if trusted && seen.count_tabs {
                self.count_tabs(app, &mut windows[first..], seen.thorough);
            }
        }

        if trusted {
            self.read_badges(seen.dock);
            if !window_server::mouse_is_down() {
                for w in windows.iter().filter(|w| w.on_screen) {
                    self.keep_clear(w.id, &w.bounds, &seen.reserved);
                }
                self.fitted = seen.reserved;
            }
        }

        self.signatures = signatures;
        // `raw` is front to back, `windows` is grouped by app.
        let focused = raw
            .iter()
            .filter(|w| Some(w.pid) == seen.frontmost && w.on_screen)
            .find(|w| windows.iter().any(|x| x.id == w.id))
            .map(|w| w.id);
        let front_to_back =
            raw.iter().map(|w| w.id).filter(|id| windows.iter().any(|x| x.id == *id)).collect();
        Snapshot {
            apps: seen.apps,
            windows,
            frontmost: seen.frontmost,
            focused,
            front_to_back,
            badges: self.badges.clone(),
            ax_trusted: trusted,
            jarred: HashSet::new(),
            surfaces: raw.iter().filter(|w| w.exists()).map(|w| w.id).collect(),
        }
    }

    fn forget_all_but(&mut self, pids: &HashSet<Pid>, raw: &[RawWindow]) {
        let ids: HashSet<WindowId> = raw.iter().map(|w| w.id).collect();
        self.apps.retain(|pid, _| pids.contains(pid));
        self.elements.retain(|id, _| ids.contains(id));
        self.titles.retain(|id, _| ids.contains(id));
        self.confirmed.retain(|id| ids.contains(id));
        self.tabs.retain(&ids);
        self.corrections.0.retain(|id, _| ids.contains(id));
    }

    /// Refreshes what Accessibility says about an app, if that may have changed.
    fn query(&mut self, pid: Pid, signature: u64, thorough: bool) {
        let now = Instant::now();
        let state = self.apps.entry(pid).or_insert(AppState {
            signature,
            changed: now,
            queried: None,
            retry_after: None,
            stale: false,
            windows: None,
        });
        if state.signature != signature {
            state.signature = signature;
            state.changed = now;
        }
        if !state.is_due(now, thorough) {
            return;
        }
        match Element::app(pid).windows() {
            Ok(list) => {
                state.queried = Some(now);
                state.retry_after = None;
                state.stale = false;
                let (infos, elements): (Vec<_>, Vec<_>) = list.into_iter().unzip();
                self.elements.extend(infos.iter().map(|i| i.id).zip(elements));
                state.windows = Some(infos);
            }
            Err(ax::Unresponsive) => state.unanswered(now),
        }
    }

    /// Fills in how many tabs these windows of one app have.
    fn count_tabs(&mut self, app: &App, windows: &mut [Window], thorough: bool) {
        let state = self.apps.get(&app.pid);
        let news = match state {
            _ if thorough => Instant::now(),
            Some(state) => state.changed + SETTLE,
            None => return,
        };
        let mut answers = state.is_some_and(|s| s.retry_after.is_none());
        for w in windows {
            if answers && let Some(element) = self.elements.get(&w.id) {
                answers = self.tabs.read(w.id, element, &app.key, news).is_ok();
            }
            w.tabs = self.tabs.of(w.id);
        }
    }

    fn read_badges(&mut self, dock: Option<Pid>) {
        let now = Instant::now();
        if self.badges_read.is_some_and(|t| now - t < BADGES) {
            return;
        }
        self.badges_read = Some(now);
        if let Some(Ok(badges)) = dock.map(|pid| Element::app(pid).dock_badges()) {
            self.badges = badges.into_iter().collect();
        }
    }

    fn keep_clear(&mut self, id: WindowId, bounds: &Rect, reserved: &[ReservedStrip]) {
        let followed = self
            .fitted
            .iter()
            .flat_map(|old| reserved.iter().map(move |new| (old, new)))
            .find_map(|(old, new)| frame_following_bar(bounds, old, new));
        let wanted =
            followed.or_else(|| reserved.iter().find_map(|s| frame_clear_of_bar(bounds, s)));
        if let Some(frame) = self.corrections.due(id, bounds, wanted)
            && let Some(element) = self.elements.get(&id)
        {
            element.resize(frame.w, frame.h);
        }
    }

    fn act(&mut self, pid: Pid, window: WindowId, action: WindowAction) {
        let element = self.elements.get(&window);
        match action {
            WindowAction::Raise => {
                if let Some(element) = element {
                    element.raise();
                }
                Element::app(pid).make_frontmost();
            }
            WindowAction::Minimize => _ = element.map(Element::minimize),
            WindowAction::Close => _ = element.map(Element::close),
        }
        if element.is_some() && action != WindowAction::Close {
            self.expect(pid, window, action == WindowAction::Minimize);
        }
        self.look_again(pid);
    }

    fn arrange(&mut self, m: &Move) {
        let Some(element) = self.elements.get(&m.window) else { return };
        let was_minimized = element.is_minimized();
        if was_minimized && !m.minimized {
            element.restore();
        }
        element.place(&m.frame);
        if m.minimized && !was_minimized {
            element.minimize();
        }
        self.expect(m.pid, m.window, m.minimized);
        self.look_again(m.pid);
    }

    fn expect(&mut self, pid: Pid, window: WindowId, minimized: bool) {
        if let Some(state) = self.apps.get_mut(&pid) {
            state.expect(window, minimized);
        }
    }

    fn retitle(&mut self, pid: Pid) {
        if let Some(state) = self.apps.get_mut(&pid) {
            state.stale = true;
        }
    }

    /// Makes sure that the next refresh asks this app again.
    fn look_again(&mut self, pid: Pid) {
        if let Some(state) = self.apps.get_mut(&pid) {
            state.changed = Instant::now();
        }
        self.changed = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_that_is_busy_minimizing_is_asked_again_soon() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let window = AxWindow { id: 1, title: "a".into(), minimized: false, standard: true };
        let mut state = AppState {
            signature: 0,
            changed: at(0),
            queried: Some(at(0)),
            retry_after: None,
            stale: false,
            windows: Some(vec![window.clone(), AxWindow { id: 2, ..window }]),
        };
        assert!(!state.is_due(at(2000), false), "nothing new to ask about");
        state.stale = true;
        assert!(state.is_due(at(2000), false), "the app said that a title changed");
        state.stale = false;
        state.expect(1, true);
        let minimized: Vec<bool> = state.windows.iter().flatten().map(|w| w.minimized).collect();
        assert_eq!(minimized, [true, false]);
        state.unanswered(at(100));
        assert!(!state.is_due(at(900), false));
        assert!(state.is_due(at(5000), false), "the old answer is not fresh");
        state.unanswered(at(5000));
        assert!(!state.is_due(at(7000), true), "it gets more time now");
        assert!(state.is_due(at(10_000), false));
    }

    #[test]
    fn stubborn_windows_are_asked_once_but_zooming_again_counts() {
        let mut c = Corrections::default();
        let zoomed = Rect::new(0.0, 30.0, 1920.0, 1050.0);
        let clear = Rect::new(0.0, 30.0, 1920.0, 1002.0);
        assert_eq!(c.due(1, &zoomed, Some(clear)), Some(clear));
        assert_eq!(c.due(1, &zoomed, Some(clear)), None, "it refused, so leave it");
        assert_eq!(c.due(1, &clear, None), None);
        assert_eq!(c.due(1, &zoomed, Some(clear)), Some(clear), "zoomed again");
    }
}
