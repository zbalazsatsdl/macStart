//! Window pairs: windows of different apps that belong together, such as an
//! editor and the browser window with its project. While one of them is in front,
//! a click on the app of the other goes to that very window. Pairs are kept in
//! the settings, so they survive a restart.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use objc2_foundation::NSPoint;
use serde::{Deserialize, Serialize};

use crate::app::{self, Controller, later, shorten};
use crate::jars;
use crate::layout::{Item, Kind, display_of};
use crate::model::{DisplayId, Pid, Snapshot, Window, WindowId};
use crate::platform::ax;
use crate::ui::hint::{self, Hint};
use crate::ui::menu::{self, Action, Entry};

/// How many colors there are to tell pairs apart.
pub const COLORS: usize = 8;

/// A window that is paired with others.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Member {
    /// The app, by its key.
    pub key: String,
    /// To find the window again after its app was closed and opened.
    pub title: Option<String>,
    pub pid: Pid,
    /// 0 while its app is not running.
    pub window: WindowId,
}

/// Windows that belong together. Usually two, but others can join them. A window
/// is in one pair at most.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    pub color: usize,
    #[serde(default)]
    pub windows: Vec<Member>,
}

/// The app of these is not running.
const AWAY: WindowId = 0;
/// A window that has been missing for this long was closed. Apps that quit close
/// their windows a while before they are gone, and those stay paired.
const GONE: Duration = Duration::from_secs(10);
/// Pairs whose apps never come back should not pile up in the settings.
const MOST: usize = 50;

impl Member {
    fn new(window: &Window, snapshot: &Snapshot) -> Option<Self> {
        Some(Self {
            key: key_of(window, snapshot)?.to_owned(),
            title: window.title.clone(),
            pid: window.pid,
            window: window.id,
        })
    }
}

impl Pair {
    fn has(&self, id: WindowId) -> bool {
        id != AWAY && self.windows.iter().any(|m| m.window == id)
    }
}

fn key_of<'a>(window: &Window, snapshot: &'a Snapshot) -> Option<&'a str> {
    snapshot.apps.iter().find(|a| a.pid == window.pid).map(|a| a.key.as_str())
}

fn pair_of(pairs: &[Pair], id: WindowId) -> Option<&Pair> {
    pairs.iter().find(|p| p.has(id))
}

fn are_paired(pairs: &[Pair], a: WindowId, b: WindowId) -> bool {
    a != b && pair_of(pairs, a).is_some_and(|p| p.has(b))
}

fn focused(snapshot: &Snapshot) -> Option<&Window> {
    snapshot.windows.iter().find(|w| snapshot.focused == Some(w.id))
}

/// Takes a window out of its pair. A window that is left alone is not paired.
fn unpair(pairs: &mut Vec<Pair>, id: WindowId) {
    for pair in pairs.iter_mut().filter(|p| p.has(id)) {
        pair.windows.retain(|m| m.window != id);
    }
    pairs.retain(|p| p.windows.len() > 1);
}

/// Pairs two windows. If only one of them has a pair, the other one joins it. If
/// both have one, `other` leaves its own.
fn join(pairs: &mut Vec<Pair>, current: Member, other: Member) {
    if are_paired(pairs, current.window, other.window) {
        return;
    }
    if pair_of(pairs, current.window).is_some() {
        unpair(pairs, other.window);
    }
    for (one, joins) in [(&current, &other), (&other, &current)] {
        if let Some(pair) = pairs.iter_mut().find(|p| p.has(one.window)) {
            pair.windows.push(joins.clone());
            return;
        }
    }
    if pairs.len() >= MOST
        && let Some(i) = pairs.iter().position(|p| p.windows.iter().all(|m| m.window == AWAY))
    {
        pairs.remove(i);
    }
    let used = |color: &usize| pairs.iter().filter(|p| p.color % COLORS == *color).count();
    let color = (0..COLORS).min_by_key(used).unwrap_or(0);
    pairs.push(Pair { color, windows: vec![current, other] });
}

/// Pairs two windows, or parts them if they are a pair already.
fn toggle(pairs: &mut Vec<Pair>, current: Member, other: Member) {
    if are_paired(pairs, current.window, other.window) {
        unpair(pairs, other.window);
    } else {
        join(pairs, current, other);
    }
}

/// How many windows are in front of this one.
fn depth(window: &Window, snapshot: &Snapshot) -> usize {
    snapshot.front_to_back.iter().position(|id| *id == window.id).unwrap_or(usize::MAX)
}

/// Which windows are meant when an icon is let go on another one.
#[derive(Debug, PartialEq)]
enum Meant {
    These(Window, Window),
    /// The first window, and one of the others.
    OneOf(Window, Vec<Window>),
}

/// It is clear which window of an app is meant if it has only one, or if one of
/// them is in front. If neither is clear, the icon that was dragged stands for the
/// window that was in front last.
fn meant(dragged: &[Window], mate: &[Window], snapshot: &Snapshot) -> Option<Meant> {
    let clear = |windows: &[Window]| match windows {
        [w] => Some(w.clone()),
        _ => windows.iter().find(|w| snapshot.focused == Some(w.id)).cloned(),
    };
    let last = || dragged.iter().min_by_key(|w| depth(w, snapshot)).cloned();
    match (clear(dragged), clear(mate)) {
        _ if dragged.is_empty() || mate.is_empty() => None,
        (Some(a), Some(b)) => Some(Meant::These(a, b)),
        (None, Some(b)) => Some(Meant::OneOf(b, dragged.to_vec())),
        (a, None) => Some(Meant::OneOf(a.or_else(last)?, mate.to_vec())),
    }
}

/// The window that a click on a button goes to, because it is paired with the
/// `current` one. `here` tells whether a window is on the monitor of the button.
///
/// A button only leads to other windows than its own if those are minimized, or
/// if it has none. Labeled buttons stand for their window and nothing else.
pub fn partner(
    pairs: &[Pair],
    item: &Item,
    current: Option<WindowId>,
    snapshot: &Snapshot,
    here: impl Fn(&Window) -> bool,
) -> Option<Window> {
    if item.kind != Kind::App || item.label.is_some() {
        return None;
    }
    let current = snapshot.windows.iter().find(|w| Some(w.id) == current)?;
    // The app that the user is in works as always.
    if item.pids.contains(&current.pid) {
        return None;
    }
    let pair = pair_of(pairs, current.id)?;
    let rank = |w: &Window| {
        if item.windows.iter().any(|x| x.id == w.id) {
            Some(0)
        } else if item.minimized || (w.minimized && snapshot.jarred.contains(&w.id)) {
            None
        } else if w.minimized && here(w) {
            Some(1)
        } else {
            item.windows.is_empty().then_some(2)
        }
    };
    let partners = snapshot.windows.iter().filter(|w| pair.has(w.id) && item.pids.contains(&w.pid));
    partners
        .filter_map(|w| Some(((rank(w)?, depth(w, snapshot)), w)))
        .min_by_key(|(order, _)| *order)
        .map(|(_, w)| w.clone())
}

/// No icon has more dots than this.
pub const DOTS: usize = 3;

/// Notes on a button which of its windows are paired, and the colors of its dots.
///
/// If the window in front is one of its own, or if a click leads to a partner of
/// that window, there is only the dot of that pair. Otherwise there is one for each
/// pair that its windows are in.
pub fn mark(item: &mut Item, pairs: &[Pair], snapshot: &Snapshot, here: impl Fn(&Window) -> bool) {
    let color = |id: WindowId| pair_of(pairs, id).map(|p| p.color);
    item.paired = item.windows.iter().filter_map(|w| Some((w.id, color(w.id)?))).collect();
    let own = item.windows.iter().any(|w| snapshot.focused == Some(w.id));
    let leads = || partner(pairs, item, snapshot.focused, snapshot, here).is_some();
    item.dots = match snapshot.focused.and_then(color).filter(|_| own || leads()) {
        Some(color) => vec![color],
        None => {
            let mut all = vec![];
            for (_, color) in &item.paired {
                if !all.contains(color) {
                    all.push(*color);
                }
            }
            all.truncate(DOTS);
            all
        }
    };
}

/// What has changed about the pairs.
#[derive(Debug, PartialEq, Eq)]
enum News {
    Nothing,
    /// Only titles, which can happen all the time.
    Titles,
    Windows,
}

/// Keeps up with what happens to paired windows. Those that were closed are no
/// longer paired. Those whose app was quit are found again by their title, unless
/// it could mean several windows. `missing` holds since when windows are gone.
fn follow(
    pairs: &mut Vec<Pair>,
    snapshot: &Snapshot,
    missing: &mut HashMap<WindowId, Instant>,
    now: Instant,
) -> News {
    // Nothing is known before the first look.
    if pairs.is_empty() || snapshot.apps.is_empty() {
        return News::Nothing;
    }
    let before = pairs.clone();
    let runs = |m: &Member| snapshot.apps.iter().any(|a| a.pid == m.pid && a.key == m.key);
    for m in pairs.iter_mut().flat_map(|p| &mut p.windows).filter(|m| m.window != AWAY) {
        if !runs(m) {
            missing.remove(&m.window);
            (m.pid, m.window) = (0, AWAY);
        } else if let Some(w) = snapshot.windows.iter().find(|w| w.id == m.window) {
            missing.remove(&m.window);
            if w.title.is_some() {
                m.title.clone_from(&w.title);
            }
        } else if snapshot.surfaces.contains(&m.window) {
            // Its app is just too busy to tell.
            missing.remove(&m.window);
        } else {
            missing.entry(m.window).or_insert(now);
        }
    }
    let closed: Vec<WindowId> =
        missing.iter().filter(|(_, since)| now - **since >= GONE).map(|(id, _)| *id).collect();
    for id in closed {
        missing.remove(&id);
        unpair(pairs, id);
    }
    missing.retain(|id, _| pairs.iter().any(|p| p.has(*id)));
    find_again(pairs, snapshot);

    let windows = |pairs: &[Pair]| -> Vec<Vec<WindowId>> {
        pairs.iter().map(|p| p.windows.iter().map(|m| m.window).collect()).collect()
    };
    if windows(&before) != windows(pairs) {
        News::Windows
    } else if before != *pairs {
        News::Titles
    } else {
        News::Nothing
    }
}

/// Looks for the windows of apps that were opened again.
fn find_again(pairs: &mut [Pair], snapshot: &Snapshot) {
    let name = |m: &Member| (m.key.clone(), m.title.clone());
    let members = || pairs.iter().flat_map(|p| &p.windows);
    let waiting: Vec<_> =
        members().filter(|m| m.window == AWAY && m.title.is_some()).map(name).collect();
    let taken: HashSet<WindowId> = members().map(|m| m.window).collect();
    for m in pairs.iter_mut().flat_map(|p| &mut p.windows) {
        let name = name(m);
        if m.window != AWAY || waiting.iter().filter(|n| **n == name).count() != 1 {
            continue;
        }
        let mut found = snapshot.windows.iter().filter(|w| {
            !taken.contains(&w.id)
                && w.title == m.title
                && key_of(w, snapshot) == Some(m.key.as_str())
        });
        if let (Some(w), None) = (found.next(), found.next()) {
            (m.pid, m.window) = (w.pid, w.id);
        }
    }
}

/// A window and its process.
type End = (WindowId, Pid);

/// Going back and forth between two windows this often, within `RECENT`, means
/// that they belong together.
const TIMES: usize = 6;
const RECENT: Duration = Duration::from_secs(10 * 60);
/// Windows that are in front for less than this were only passed on the way.
const DWELL: Duration = Duration::from_secs(1);

/// Notices when the user keeps switching between the same two windows.
#[derive(Default)]
struct Switches {
    /// The window in front, and since when.
    front: Option<(End, Instant)>,
    /// The last one that was in front for long enough.
    settled: Option<End>,
    recent: VecDeque<(Instant, End, End)>,
    /// The user has been asked about these.
    asked: HashSet<(WindowId, WindowId)>,
}

fn in_order(a: WindowId, b: WindowId) -> (WindowId, WindowId) {
    (a.min(b), a.max(b))
}

impl Switches {
    /// Takes in which window is in front. Returns the last two if the user has
    /// kept switching between them, and was not asked about them yet.
    fn look(&mut self, front: Option<End>, now: Instant) -> Option<(WindowId, WindowId)> {
        if self.front.map(|(end, _)| end) != front {
            self.front = front.map(|end| (end, now));
        }
        let (end, _) = self.front.filter(|(_, since)| now - *since >= DWELL)?;
        let last = self.settled.replace(end).filter(|last| *last != end)?;
        self.recent.retain(|(at, ..)| now - *at < RECENT);
        self.recent.push_back((now, last, end));
        let both = in_order(last.0, end.0);
        (self.is_habit(last, end) && !self.asked.contains(&both)).then_some((last.0, end.0))
    }

    /// Whether these two make up most of the switching between them and the app
    /// of the other.
    fn is_habit(&self, a: End, b: End) -> bool {
        let count = |test: &dyn Fn(End, End) -> bool| {
            self.recent.iter().filter(|(_, x, y)| test(*x, *y) || test(*y, *x)).count()
        };
        let together = count(&|x, y| x == a && y == b);
        let mostly = |all: usize| together * 4 >= all * 3;
        a.1 != b.1
            && together >= TIMES
            && mostly(count(&|x, y| x == a && y.1 == b.1))
            && mostly(count(&|x, y| x == b && y.1 == a.1))
    }
}

/// Whether pairing two windows would help, and does not go against pairs that
/// the user has made.
fn worth_pairing(pairs: &[Pair], a: &Window, b: &Window, snapshot: &Snapshot) -> bool {
    let (Some(key_a), Some(key_b)) = (key_of(a, snapshot), key_of(b, snapshot)) else {
        return false;
    };
    let several = |pid: Pid| snapshot.windows.iter().filter(|w| w.pid == pid).count() > 1;
    let (pair_a, pair_b) = (pair_of(pairs, a.id), pair_of(pairs, b.id));
    let with = |pair: Option<&Pair>, key: &str| {
        pair.is_some_and(|p| p.windows.iter().any(|m| m.key == key))
    };
    key_a != key_b
        && (several(a.pid) || several(b.pid))
        && !(pair_a.is_some() && pair_b.is_some())
        && !with(pair_a, key_b)
        && !with(pair_b, key_a)
}

/// What the controller remembers about pairs besides the settings.
#[derive(Default)]
pub struct Pairing {
    missing: HashMap<WindowId, Instant>,
    switches: Switches,
    /// The windows that the hint is about, while it shows.
    suggested: Option<(Window, Window)>,
    /// Makes the scheduled end of an earlier hint void.
    hint: u64,
}

/// A suggestion goes away after this long.
const PATIENCE: Duration = Duration::from_secs(15);
/// But not while the pointer is on it.
const LINGER: Duration = Duration::from_secs(3);

impl Controller {
    fn edit_pairs(&self, change: impl FnOnce(&mut Vec<Pair>)) {
        change(&mut self.config.borrow_mut().pairs);
        self.save();
        self.update_items();
    }

    /// The window that a click on this button goes to because of the `current` one.
    pub fn partner(
        &self,
        display: DisplayId,
        item: &Item,
        current: Option<WindowId>,
    ) -> Option<Window> {
        let displays = app::displays(self.mtm);
        let mut snapshot = self.snapshot.borrow().as_ref().clone();
        let config = self.config.borrow();
        if config.window_jars {
            snapshot.jarred = jars::put_away(&config.jars, &snapshot);
        }
        let here = |w: &Window| display_of(&w.bounds, &displays) == Some(display);
        partner(&config.pairs, item, current, &snapshot, here)
    }

    /// The windows that an icon stands for when it is paired. An app without any on
    /// this monitor can have some on others.
    fn windows_to_pair(&self, item: &Item) -> Vec<Window> {
        if item.kind != Kind::App || !item.windows.is_empty() {
            return item.windows.clone();
        }
        let snapshot = self.snapshot.borrow();
        snapshot.windows.iter().filter(|w| item.pids.contains(&w.pid)).cloned().collect()
    }

    pub fn can_pair(&self, item: &Item) -> bool {
        item.kind == Kind::App && !self.windows_to_pair(item).is_empty()
    }

    /// The button, on any bar, that an icon would be paired with if it was let go
    /// at a point in AppKit screen coordinates.
    pub fn mate_at(&self, from: DisplayId, item: &Item, at: NSPoint) -> Option<(DisplayId, Item)> {
        if !self.can_pair(item) {
            return None;
        }
        self.bars().iter().find_map(|bar| {
            let mate = bar.view.mate_at(item, at, bar.display == from)?;
            self.can_pair(&mate).then_some((bar.display, mate))
        })
    }

    /// An icon was let go on that of another app, on this monitor. Asks which
    /// window is meant if that is not clear.
    pub fn pair_items(&self, dragged: &Item, display: DisplayId, mate: &Item) {
        let snapshot = self.snapshot.borrow().clone();
        let windows = (self.windows_to_pair(dragged), self.windows_to_pair(mate));
        match meant(&windows.0, &windows.1, &snapshot) {
            None => {}
            // The dragged one comes to the other, so that is whose pair counts.
            Some(Meant::These(dragged, mate)) => self.pair(&mate, &dragged, join),
            Some(Meant::OneOf(window, others)) => {
                let id = mate.id.clone();
                // The bar first has to finish the drag.
                later(Duration::ZERO, move |app| app.ask_mate(display, &id, &window, &others));
            }
        }
    }

    fn ask_mate(&self, display: DisplayId, id: &str, window: &Window, others: &[Window]) {
        let Some(view) = self.view(display) else { return };
        let Some((x, y)) = view.menu_point(id) else { return };
        let mut entries = vec![];
        {
            let snapshot = self.snapshot.borrow().clone();
            let config = self.config.borrow();
            entries.push(Entry::Note(format!("Pair “{}” With", label(window, &snapshot, 40))));
            entries.extend(others.iter().map(|w| {
                let paired = are_paired(&config.pairs, window.id, w.id);
                let action = Action::Pair(window.clone(), w.clone());
                Entry::checked(label(w, &snapshot, 60), action, paired)
            }));
        }
        self.close_flyout();
        view.calm();
        menu::show(entries, &view, x, y);
    }

    /// Pairs two windows, or parts them if they are a pair already.
    pub fn toggle_pair(&self, current: &Window, other: &Window) {
        self.pair(current, other, toggle);
    }

    fn pair(&self, current: &Window, other: &Window, how: fn(&mut Vec<Pair>, Member, Member)) {
        // Without it, only whole apps can be brought forward.
        if !ax::is_trusted() {
            self.allow_accessibility();
            return;
        }
        self.close_hint();
        let snapshot = self.snapshot.borrow().clone();
        let members = (Member::new(current, &snapshot), Member::new(other, &snapshot));
        if let (Some(current), Some(other)) = members {
            self.edit_pairs(|pairs| how(pairs, current, other));
        }
    }

    pub fn unpair(&self, id: WindowId) {
        self.edit_pairs(|pairs| unpair(pairs, id));
    }

    /// What the menu of these windows says about pairs.
    pub fn pair_entries(&self, windows: &[Window]) -> Vec<Entry> {
        let snapshot = self.snapshot.borrow().clone();
        let config = self.config.borrow();
        let front = focused(&snapshot);
        let with_front = |w: &Window| front.is_some_and(|f| are_paired(&config.pairs, f.id, w.id));
        let mut out = vec![];
        if let Some(front) = front {
            let title = pair_title(front, &snapshot);
            let entry = |title: String, w: &Window| {
                Entry::checked(title, Action::Pair(front.clone(), w.clone()), with_front(w))
            };
            let others: Vec<&Window> =
                windows.iter().filter(|w| may_pair(front, w, &snapshot)).collect();
            match others.as_slice() {
                [] => {}
                [w] => out.push(entry(title, w)),
                _ => {
                    let rows = others.iter().map(|w| entry(label(w, &snapshot, 50), w));
                    out.push(Entry::Submenu(title, rows.collect()));
                }
            }
        }
        let paired: Vec<&Window> = windows
            .iter()
            .filter(|w| pair_of(&config.pairs, w.id).is_some() && !with_front(w))
            .collect();
        match paired.as_slice() {
            [] => {}
            [w] => out.push(Entry::new("Unpair", Action::Unpair(w.id))),
            _ => {
                let row = |w: &&Window| Entry::new(label(w, &snapshot, 50), Action::Unpair(w.id));
                out.push(Entry::Submenu("Unpair".to_owned(), paired.iter().map(row).collect()));
            }
        }
        out
    }

    /// Keeps up with paired windows that were closed or opened again.
    pub fn follow_pairs(&self) {
        let snapshot = self.snapshot.borrow().clone();
        let news = {
            let missing = &mut self.pairing.borrow_mut().missing;
            follow(&mut self.config.borrow_mut().pairs, &snapshot, missing, Instant::now())
        };
        match news {
            News::Nothing => {}
            News::Titles => self.save_at_quit(),
            News::Windows => {
                self.save();
                self.update_items();
            }
        }
    }

    /// Looks at which window is in front, now and once it has been for a while.
    pub fn follow_switches(&self) {
        self.note_front();
        later(DWELL + Duration::from_millis(50), Controller::note_front);
    }

    fn note_front(&self) {
        if !self.config.borrow().suggest_pairs {
            self.pairing.borrow_mut().switches = Switches::default();
            return;
        }
        let snapshot = self.snapshot.borrow().clone();
        let front = focused(&snapshot).map(|w| (w.id, w.pid));
        let habit = self.pairing.borrow_mut().switches.look(front, Instant::now());
        let Some((from, to)) = habit.filter(|_| snapshot.ax_trusted) else { return };
        let window = |id| snapshot.windows.iter().find(|w| w.id == id);
        if let (Some(from), Some(to)) = (window(from), window(to))
            && worth_pairing(&self.config.borrow().pairs, from, to, &snapshot)
        {
            self.suggest_pair(from, to, &snapshot);
        }
    }

    /// Asks above the button of the window in front whether to pair it with the
    /// one before. Each two windows are asked about once.
    fn suggest_pair(&self, from: &Window, to: &Window, snapshot: &Snapshot) {
        let displays = app::displays(self.mtm);
        let Some(display) = display_of(&to.bounds, &displays) else { return };
        let button = self.view(display).and_then(|view| {
            view.items().into_iter().find(|i| i.windows.iter().any(|w| w.id == to.id))
        });
        let Some((_, button, screen)) = button.and_then(|i| self.button_place(display, &i.id))
        else {
            return;
        };
        if self.has_flyout() {
            return;
        }
        let hint = {
            let mut pairing = self.pairing.borrow_mut();
            pairing.switches.asked.insert(in_order(from.id, to.id));
            pairing.suggested = Some((from.clone(), to.clone()));
            pairing.hint += 1;
            pairing.hint
        };
        let row = |w: &Window| hint::Row {
            path: snapshot.apps.iter().find(|a| a.pid == w.pid).and_then(|a| a.path.clone()),
            title: label(w, snapshot, 200),
        };
        self.hint.get().show([row(from), row(to)], button, screen);
        end_hint(PATIENCE, hint);
    }

    /// The user has answered the suggestion.
    pub fn answer_hint(&self, pair: bool) {
        let suggested = self.pairing.borrow_mut().suggested.take();
        self.close_hint();
        if let Some((from, to)) = suggested.filter(|_| pair) {
            self.pair(&from, &to, join);
        }
    }

    pub fn close_hint(&self) {
        self.pairing.borrow_mut().suggested = None;
        if let Some(hint) = self.hint.existing() {
            hint.close();
        }
    }
}

fn end_hint(after: Duration, id: u64) {
    later(after, move |app| {
        if app.pairing.borrow().hint != id {
            return;
        }
        if app.hint.existing().is_some_and(|hint: std::rc::Rc<Hint>| hint.is_pointed_at()) {
            end_hint(LINGER, id);
        } else {
            app.close_hint();
        }
    });
}

/// Only windows of different apps can be paired: the click that leads from one to
/// the other is on the icon of an app.
fn may_pair(front: &Window, other: &Window, snapshot: &Snapshot) -> bool {
    match (key_of(front, snapshot), key_of(other, snapshot)) {
        (Some(a), Some(b)) => a != b,
        _ => false,
    }
}

/// The title of a window, or else the name of its app.
fn label(window: &Window, snapshot: &Snapshot, max: usize) -> String {
    let app = || snapshot.apps.iter().find(|a| a.pid == window.pid).map(|a| a.name.as_str());
    shorten(window.title.as_deref().or_else(app).unwrap_or("Untitled"), max)
}

/// What the menu calls pairing with the window in front. It names the app too, as
/// the title alone can read like a part of the command.
fn pair_title(front: &Window, snapshot: &Snapshot) -> String {
    let app = snapshot.apps.iter().find(|a| a.pid == front.pid).map(|a| a.name.as_str());
    let title = front.title.as_deref().filter(|t| !t.is_empty()).map(|t| shorten(t, 40));
    match (app, title) {
        (Some(app), Some(title)) => format!("Pair with {app} Window “{title}”"),
        (Some(app), None) => format!("Pair with {app} Window"),
        (None, title) => format!("Pair with “{}”", title.as_deref().unwrap_or("Untitled")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PinsOn;
    use crate::geometry::Rect;
    use crate::layout::{items_for, split};
    use crate::model::{App, Display};

    /// The two projects of an editor (app 1) and their pages in a browser (app 2),
    /// all on the first monitor.
    const STOREFRONT: WindowId = 1;
    const ADMIN: WindowId = 2;
    const PORT_3000: WindowId = 11;
    const PORT_4000: WindowId = 12;
    const MAIL: WindowId = 13;
    const TERMINAL: WindowId = 21;

    fn window(id: WindowId, x: f64) -> Window {
        Window {
            id,
            pid: (id / 10 + 1) as Pid,
            title: Some(format!("title {id}")),
            bounds: Rect::new(x, 0.0, 800.0, 600.0),
            minimized: false,
            on_screen: true,
            tabs: 0,
        }
    }

    fn app(pid: Pid) -> App {
        App {
            pid,
            // Processes 1 to 9 are different apps, and 11 is app 1 opened again.
            key: format!("app{}", pid % 10),
            name: format!("App {}", pid % 10),
            path: None,
            hidden: false,
            launching: false,
        }
    }

    fn desk(focused: WindowId) -> Snapshot {
        let ids = [STOREFRONT, ADMIN, PORT_3000, PORT_4000, MAIL, TERMINAL];
        Snapshot {
            apps: vec![app(1), app(2), app(3)],
            windows: ids.iter().map(|id| window(*id, 0.0)).collect(),
            focused: Some(focused),
            front_to_back: vec![focused, MAIL, PORT_4000, PORT_3000, ADMIN, STOREFRONT],
            surfaces: ids.into(),
            ax_trusted: true,
            ..Default::default()
        }
    }

    fn member(id: WindowId) -> Member {
        Member::new(&window(id, 0.0), &desk(id)).unwrap()
    }

    fn joined(links: &[(WindowId, WindowId)]) -> Vec<Pair> {
        let mut pairs = vec![];
        links.iter().for_each(|(a, b)| join(&mut pairs, member(*a), member(*b)));
        pairs
    }

    fn ids(pairs: &[Pair]) -> Vec<Vec<WindowId>> {
        pairs.iter().map(|p| p.windows.iter().map(|m| m.window).collect()).collect()
    }

    fn projects() -> Vec<Pair> {
        joined(&[(STOREFRONT, PORT_3000), (ADMIN, PORT_4000)])
    }

    fn displays() -> Vec<Display> {
        let display = |id: DisplayId, x| Display {
            id,
            name: String::new(),
            primary: id == 1,
            bounds: Rect::new(x, 0.0, 1000.0, 800.0),
        };
        vec![display(1, 0.0), display(2, 1000.0)]
    }

    fn on(display: DisplayId) -> impl Fn(&Window) -> bool {
        move |w| display_of(&w.bounds, &displays()) == Some(display)
    }

    fn buttons(snapshot: &Snapshot, display: usize) -> Vec<Item> {
        let displays = displays();
        items_for(&displays[display], &displays, snapshot, &[], PinsOn::AllMonitors)
    }

    /// Where a click on an app on the first monitor leads.
    fn leads(pairs: &[Pair], s: &Snapshot, key: &str) -> Option<WindowId> {
        let item = buttons(s, 0).into_iter().find(|i| i.key == key && !i.minimized)?;
        partner(pairs, &item, s.focused, s, on(1)).map(|w| w.id)
    }

    #[test]
    fn the_same_icon_leads_to_the_window_of_the_project_and_back() {
        let pairs = projects();
        assert_eq!(leads(&pairs, &desk(STOREFRONT), "app2"), Some(PORT_3000));
        assert_eq!(leads(&pairs, &desk(ADMIN), "app2"), Some(PORT_4000));
        assert_eq!(leads(&pairs, &desk(PORT_3000), "app1"), Some(STOREFRONT));
        assert_eq!(leads(&pairs, &desk(PORT_4000), "app1"), Some(ADMIN));
    }

    #[test]
    fn everything_else_works_as_always() {
        let pairs = projects();
        assert_eq!(leads(&pairs, &desk(STOREFRONT), "app1"), None, "the app one is in");
        assert_eq!(leads(&pairs, &desk(STOREFRONT), "app3"), None, "it is not paired");
        assert_eq!(leads(&pairs, &desk(MAIL), "app1"), None, "nor is this one");
        let s = Snapshot { focused: None, ..desk(MAIL) };
        assert_eq!(leads(&pairs, &s, "app1"), None);
        let s = desk(STOREFRONT);
        for item in split(&buttons(&s, 0), s.focused) {
            assert_eq!(partner(&pairs, &item, s.focused, &s, on(1)), None, "it has its own window");
        }
    }

    #[test]
    fn of_several_partners_the_one_in_front_last_is_meant() {
        let pairs = joined(&[(STOREFRONT, PORT_3000), (STOREFRONT, MAIL)]);
        assert_eq!(ids(&pairs), [[STOREFRONT, PORT_3000, MAIL]]);
        assert_eq!(leads(&pairs, &desk(STOREFRONT), "app2"), Some(MAIL));
    }

    #[test]
    fn a_minimized_partner_comes_back_but_not_out_of_a_jar() {
        let pairs = projects();
        let mut s = desk(STOREFRONT);
        s.windows.iter_mut().filter(|w| w.id == PORT_3000).for_each(|w| w.minimized = true);
        assert_eq!(leads(&pairs, &s, "app2"), Some(PORT_3000));
        s.jarred.insert(PORT_3000);
        assert_eq!(leads(&pairs, &s, "app2"), None);
        // The button for minimized windows never leads to others.
        let mut s = desk(STOREFRONT);
        s.windows.iter_mut().filter(|w| w.id == MAIL).for_each(|w| w.minimized = true);
        let item = buttons(&s, 0).into_iter().find(|i| i.minimized).unwrap();
        assert_eq!(partner(&pairs, &item, s.focused, &s, on(1)), None);
    }

    #[test]
    fn a_partner_on_another_monitor_is_meant_if_the_app_has_no_window_here() {
        let pairs = projects();
        let mut s = desk(STOREFRONT);
        s.windows.iter_mut().filter(|w| w.id == PORT_3000).for_each(|w| w.bounds.x = 1000.0);
        assert_eq!(leads(&pairs, &s, "app2"), None, "this button has windows of its own");
        s.windows.iter_mut().filter(|w| w.pid == 2).for_each(|w| w.bounds.x = 1000.0);
        let mut pinned = buttons(&s, 1).into_iter().find(|i| i.key == "app2").unwrap();
        pinned.windows.clear();
        let leads = partner(&pairs, &pinned, s.focused, &s, on(1));
        assert_eq!(leads.map(|w| w.id), Some(PORT_3000));
    }

    #[test]
    fn dots_show_where_a_click_leads() {
        let pairs = projects();
        let dots = |s: &Snapshot, split_up: bool| -> Vec<Vec<usize>> {
            let mut items = buttons(s, 0);
            if split_up {
                items = split(&items, s.focused);
            }
            items.iter_mut().for_each(|i| mark(i, &pairs, s, on(1)));
            items.iter().map(|i| i.dots.clone()).collect()
        };
        assert_eq!(dots(&desk(STOREFRONT), false), [vec![0], vec![0], vec![]]);
        assert_eq!(dots(&desk(PORT_4000), false), [vec![1], vec![1], vec![]]);
        assert_eq!(dots(&desk(TERMINAL), false), [vec![0, 1], vec![0, 1], vec![]], "all of them");
        let labeled = [vec![0], vec![1], vec![0], vec![1], vec![], vec![]];
        assert_eq!(dots(&desk(TERMINAL), true), labeled);
        let mut item = buttons(&desk(MAIL), 0).remove(1);
        mark(&mut item, &pairs, &desk(MAIL), on(1));
        assert_eq!(item.paired, [(PORT_3000, 0), (PORT_4000, 1)], "for the flyout");
    }

    #[test]
    fn letting_go_of_an_icon_asks_only_if_the_window_is_not_clear() {
        let w = |id| window(id, 0.0);
        let (editor, browser) = ([w(STOREFRONT), w(ADMIN)], [w(PORT_3000), w(PORT_4000)]);
        let terminal = [w(TERMINAL)];
        let s = desk(ADMIN);
        let these = |a, b| Some(Meant::These(w(a), w(b)));
        assert_eq!(meant(&terminal, &editor, &s), these(TERMINAL, ADMIN), "it is in front");
        assert_eq!(meant(&editor, &terminal, &s), these(ADMIN, TERMINAL));
        let ask = |id, of: &[Window]| Some(Meant::OneOf(w(id), of.to_vec()));
        assert_eq!(meant(&editor, &browser, &s), ask(ADMIN, &browser));
        assert_eq!(meant(&browser, &editor, &s), ask(ADMIN, &browser), "either way");
        assert_eq!(meant(&browser, &terminal, &s), ask(TERMINAL, &browser));
        let s = desk(MAIL);
        assert_eq!(meant(&browser, &editor, &s), ask(PORT_4000, &editor), "it was in front last");
        assert_eq!(meant(&[], &editor, &s), None);
        assert_eq!(meant(&editor, &[], &s), None);
    }

    #[test]
    fn pairing_joins_moves_and_parts() {
        // A third window joins, whichever of the two is in front.
        let pairs = joined(&[(STOREFRONT, PORT_3000), (TERMINAL, PORT_3000)]);
        assert_eq!(ids(&pairs), [[STOREFRONT, PORT_3000, TERMINAL]]);
        // If both have a pair, the other one leaves its own.
        let mut pairs = projects();
        toggle(&mut pairs, member(STOREFRONT), member(PORT_4000));
        assert_eq!(ids(&pairs), [[STOREFRONT, PORT_3000, PORT_4000]], "one alone is no pair");
        toggle(&mut pairs, member(STOREFRONT), member(PORT_4000));
        toggle(&mut pairs, member(PORT_3000), member(STOREFRONT));
        assert!(pairs.is_empty());
    }

    #[test]
    fn the_menu_names_the_app_and_the_window_to_pair_with() {
        let mut s = desk(STOREFRONT);
        assert_eq!(pair_title(&s.windows[0], &s), "Pair with App 1 Window “title 1”");
        s.windows[0].title = None;
        assert_eq!(pair_title(&s.windows[0], &s), "Pair with App 1 Window");
    }

    #[test]
    fn pairs_have_different_colors_as_long_as_there_are_some() {
        let mut pairs = vec![];
        for i in 0..COLORS as WindowId + 1 {
            join(&mut pairs, Member { window: 100 + i, ..member(ADMIN) }, {
                Member { window: 200 + i, ..member(MAIL) }
            });
        }
        let colors: Vec<usize> = pairs.iter().map(|p| p.color).collect();
        assert_eq!(colors, [0, 1, 2, 3, 4, 5, 6, 7, 0]);
        unpair(&mut pairs, 103);
        join(&mut pairs, member(ADMIN), member(MAIL));
        assert_eq!(pairs.last().unwrap().color, 3, "it is free again");
    }

    #[test]
    fn closed_windows_part_but_those_of_apps_that_quit_are_found_again() {
        let now = Instant::now();
        let mut missing = HashMap::new();
        let mut pairs = projects();
        let mut s = desk(STOREFRONT);
        assert_eq!(follow(&mut pairs, &s, &mut missing, now), News::Nothing);
        s.windows[0].title = Some("renamed".into());
        assert_eq!(follow(&mut pairs, &s, &mut missing, now), News::Titles);

        // The browser is busy, and then one of its windows is closed.
        s.windows.retain(|w| w.id != PORT_3000);
        assert_eq!(follow(&mut pairs, &s, &mut missing, now), News::Nothing);
        assert_eq!(follow(&mut pairs, &s, &mut missing, now + GONE), News::Nothing);
        s.surfaces.remove(&PORT_3000);
        assert_eq!(follow(&mut pairs, &s, &mut missing, now + GONE), News::Nothing);
        assert_eq!(follow(&mut pairs, &s, &mut missing, now + 2 * GONE), News::Windows);
        assert_eq!(ids(&pairs), [[ADMIN, PORT_4000]]);

        // The editor quits. Its windows go first.
        let later = now + 3 * GONE;
        s.windows.retain(|w| w.pid != 1);
        s.surfaces.remove(&ADMIN);
        assert_eq!(follow(&mut pairs, &s, &mut missing, later), News::Nothing);
        s.apps.retain(|a| a.pid != 1);
        assert_eq!(follow(&mut pairs, &s, &mut missing, later), News::Windows);
        assert_eq!(ids(&pairs), [[AWAY, PORT_4000]]);
        assert_eq!(follow(&mut pairs, &s, &mut missing, later + 9 * GONE), News::Nothing);

        // It comes back with other numbers. Two equal titles would be a guess.
        s.apps.push(app(11));
        let back = |id| Window { pid: 11, title: Some("title 2".into()), ..window(id, 0.0) };
        s.windows.extend([back(101), back(102)]);
        assert_eq!(follow(&mut pairs, &s, &mut missing, later), News::Nothing);
        s.windows.pop();
        assert_eq!(follow(&mut pairs, &s, &mut missing, later), News::Windows);
        assert_eq!(ids(&pairs), [[101, PORT_4000]]);
        assert_eq!(pairs[0].windows[0].pid, 11);
    }

    #[test]
    fn nothing_is_forgotten_before_the_first_look() {
        let (mut pairs, mut missing) = (projects(), HashMap::new());
        let news = follow(&mut pairs, &Snapshot::default(), &mut missing, Instant::now());
        assert_eq!((news, pairs), (News::Nothing, projects()));
    }

    /// Goes through these windows, two seconds each. Returns after how many of
    /// them there was something to suggest.
    fn suggested(switches: &mut Switches, windows: &[WindowId]) -> Option<usize> {
        let start = Instant::now();
        windows.iter().enumerate().position(|(i, id)| {
            let at = start + Duration::from_secs(2 * i as u64);
            let end = Some((*id, window(*id, 0.0).pid));
            assert_eq!(switches.look(end, at), None, "it may only be passed on the way");
            switches.look(end, at + DWELL).is_some()
        })
    }

    #[test]
    fn going_back_and_forth_is_noticed() {
        let back_and_forth = [STOREFRONT, PORT_3000].repeat(5);
        let mut switches = Switches::default();
        assert_eq!(suggested(&mut switches, &back_and_forth), Some(TIMES));
        let mut switches = Switches::default();
        switches.asked.insert(in_order(PORT_3000, STOREFRONT));
        assert_eq!(suggested(&mut switches, &back_and_forth), None, "asked already");
        let one_app = [PORT_3000, MAIL].repeat(5);
        assert_eq!(suggested(&mut Switches::default(), &one_app), None);
        // The browser windows take turns, so none of them belongs to the editor.
        let mixed = [STOREFRONT, PORT_3000, STOREFRONT, MAIL].repeat(8);
        assert_eq!(suggested(&mut Switches::default(), &mixed), None);
    }

    #[test]
    fn old_and_brief_visits_do_not_count() {
        let start = Instant::now();
        let mut switches = Switches::default();
        let ends = [(STOREFRONT, 1), (PORT_3000, 2)];
        for i in 0..20u32 {
            let at = start + i * Duration::from_secs(150);
            switches.look(Some(ends[i as usize % 2]), at);
            assert_eq!(switches.look(Some(ends[i as usize % 2]), at + DWELL), None);
        }
        let mut switches = Switches::default();
        for i in 0..20u32 {
            let at = start + i * Duration::from_millis(500);
            assert_eq!(switches.look(Some(ends[i as usize % 2]), at), None);
        }
    }

    #[test]
    fn only_useful_pairs_are_suggested() {
        let s = desk(STOREFRONT);
        let worth =
            |pairs: &[Pair], a, b| worth_pairing(pairs, &window(a, 0.0), &window(b, 0.0), &s);
        assert!(worth(&[], STOREFRONT, PORT_3000));
        assert!(worth(&[], TERMINAL, PORT_3000), "one of the two has several windows");
        assert!(!worth(&projects(), STOREFRONT, PORT_3000), "they are paired");
        assert!(!worth(&projects(), STOREFRONT, MAIL), "it has a partner in that app");
        assert!(worth(&projects(), TERMINAL, PORT_3000), "it can join");
        let mut few = desk(STOREFRONT);
        few.windows.retain(|w| [STOREFRONT, PORT_3000].contains(&w.id));
        let (a, b) = (window(STOREFRONT, 0.0), window(PORT_3000, 0.0));
        assert!(!worth_pairing(&[], &a, &b, &few), "a click goes there anyway");
    }

    #[test]
    fn only_windows_of_different_apps_can_be_paired() {
        let s = desk(STOREFRONT);
        let may = |a, b| may_pair(&window(a, 0.0), &window(b, 0.0), &s);
        assert!(may(STOREFRONT, PORT_3000));
        assert!(!may(STOREFRONT, ADMIN) && !may(STOREFRONT, STOREFRONT));
    }
}
