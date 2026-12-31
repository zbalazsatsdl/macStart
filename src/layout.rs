//! What each bar shows, where the buttons go, and what a click means.

use crate::config::{Alignment, Combine, PREDEFINED, PinsOn};
use crate::geometry::Rect;
use crate::model::{Display, DisplayId, Pid, Snapshot, Window, WindowId};

/// What a button stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    App,
    /// Opens Spotlight.
    Launcher,
    /// Something is wrong, and a click helps.
    Warning,
    /// A group of windows, by its number.
    Jar {
        id: u64,
        open: bool,
    },
    Folder,
    Trash {
        full: bool,
    },
}

/// One taskbar button: an application on one monitor, its minimized windows
/// there, one window of either, or something else that is always there.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Tells the buttons of one bar apart. An app can have several of them.
    pub id: String,
    pub kind: Kind,
    pub key: String,
    pub name: String,
    pub path: Option<String>,
    pub pinned: bool,
    /// Every process behind this button. Empty if the app is not running.
    pub pids: Vec<Pid>,
    /// This app's windows on this monitor, oldest first.
    pub windows: Vec<Window>,
    /// The app is open as far as this monitor goes: it has a window here, or it
    /// has none anywhere and this is the primary monitor.
    pub open: bool,
    /// Stands for the app's minimized windows only.
    pub minimized: bool,
    /// The focused window belongs to this button.
    pub active: bool,
    pub badge: Option<String>,
    /// How long nobody has used the app, from 0 to 1.
    pub dust: f64,
    /// MacStart will tell when something in this app is done.
    pub watched: bool,
    /// Something is done, and nobody has looked yet.
    pub done: bool,
    /// The app is starting.
    pub launching: bool,
    /// How busy the app keeps the processor, from 0 to 1.
    pub heat: f64,
    /// The paths of the apps in a jar.
    pub contents: Vec<String>,
    /// The text next to the icon. Only the button of a single window has one.
    pub label: Option<String>,
    /// Another button of this app comes first, and carries what concerns the
    /// whole app, so that it does not show once for every window.
    pub extra: bool,
    /// Which of the windows are paired with others, and the color of each pair.
    pub paired: Vec<(WindowId, usize)>,
    /// The colors of the dots below the icon.
    pub dots: Vec<usize>,
}

impl Item {
    fn new(key: &str, name: &str, path: Option<String>, pinned: bool) -> Self {
        Self {
            id: key.to_owned(),
            kind: Kind::App,
            key: key.to_owned(),
            name: name.to_owned(),
            path,
            pinned,
            pids: vec![],
            windows: vec![],
            open: false,
            minimized: false,
            active: false,
            badge: None,
            dust: 0.0,
            watched: false,
            done: false,
            launching: false,
            heat: 0.0,
            contents: vec![],
            label: None,
            extra: false,
            paired: vec![],
            dots: vec![],
        }
    }

    /// A button that does not stand for an app.
    fn special(kind: Kind, id: String, name: &str, path: Option<String>) -> Self {
        Self { id, kind, ..Self::new("", name, path, false) }
    }

    pub fn launcher() -> Self {
        Self::special(Kind::Launcher, "macstart launcher".to_owned(), "Search", None)
    }

    pub fn warning() -> Self {
        let name = "MacStart needs the Accessibility permission. Click to allow it.";
        Self::special(Kind::Warning, "macstart warning".to_owned(), name, None)
    }

    pub fn jar(id: u64, open: bool, name: &str, contents: Vec<String>) -> Self {
        let kind = Kind::Jar { id, open };
        Self { contents, ..Self::special(kind, format!("jar {id}"), name, None) }
    }

    pub fn folder(path: &str, name: &str) -> Self {
        Self::special(Kind::Folder, format!("folder {path}"), name, Some(path.to_owned()))
    }

    pub fn trash(full: bool) -> Self {
        Self::special(Kind::Trash { full }, "macstart trash".to_owned(), "Trash", None)
    }

    pub fn running(&self) -> bool {
        !self.pids.is_empty()
    }

    /// How many things are open behind this button: the tabs of its windows, and
    /// the windows without tabs. Nothing if that is no news.
    pub fn count(&self) -> Option<usize> {
        let count = self.windows.iter().map(|w| w.tabs.max(1)).sum();
        (count > 1).then_some(count)
    }

    /// Apps can be put in another order.
    pub fn movable(&self) -> bool {
        self.kind == Kind::App && !self.minimized && !self.beside_folders()
    }

    /// The predefined apps have a fixed place next to the folders once they are
    /// pinned, also while they run.
    fn beside_folders(&self) -> bool {
        let predefined = || PREDEFINED.iter().any(|(key, _)| *key == self.key);
        self.kind == Kind::App && self.pinned && !self.minimized && predefined()
    }
}

/// A pinned application, resolved to something displayable.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub key: String,
    pub name: String,
    pub path: Option<String>,
}

/// The display a window belongs to: the one showing most of it, or the closest
/// one if it is entirely off screen.
pub fn display_of(bounds: &Rect, displays: &[Display]) -> Option<DisplayId> {
    displays
        .iter()
        .max_by(|a, b| {
            let (oa, ob) = (bounds.overlap_area(&a.bounds), bounds.overlap_area(&b.bounds));
            oa.total_cmp(&ob).then_with(|| {
                bounds.distance_sq(&b.bounds).total_cmp(&bounds.distance_sq(&a.bounds))
            })
        })
        .map(|d| d.id)
}

/// Whether a monitor has the pinned apps, the folders and the Trash.
pub fn shows_pins(display: &Display, pins_on: PinsOn) -> bool {
    display.primary || pins_on == PinsOn::AllMonitors
}

/// Puts the buttons that do not depend on what is running around the others, and
/// the predefined apps between the jars and the folders.
pub fn furnish(apps: Vec<Item>, warn: bool, places: &[Item]) -> Vec<Item> {
    let mut out = vec![Item::launcher()];
    if warn {
        out.push(Item::warning());
    }
    let (beside, others): (Vec<Item>, Vec<Item>) = apps.into_iter().partition(Item::beside_folders);
    out.extend(others);
    let jars = places.iter().take_while(|p| matches!(p.kind, Kind::Jar { .. })).count();
    out.extend_from_slice(&places[..jars]);
    out.extend(beside);
    out.extend_from_slice(&places[jars..]);
    out
}

/// Builds the buttons for the apps on one monitor.
///
/// Pinned apps come first in pin order, then running apps in launch order. A
/// running app without any window has no monitor, so the primary one adopts it.
/// Minimized windows get buttons of their own at the end, one for each app.
pub fn items_for(
    display: &Display,
    displays: &[Display],
    snapshot: &Snapshot,
    pins: &[Pin],
    pins_on: PinsOn,
) -> Vec<Item> {
    let show_all_pins = shows_pins(display, pins_on);
    let mut items: Vec<Item> =
        pins.iter().map(|p| Item::new(&p.key, &p.name, p.path.clone(), true)).collect();

    for app in &snapshot.apps {
        let i = items.iter().position(|i| i.key == app.key).unwrap_or_else(|| {
            items.push(Item::new(&app.key, &app.name, app.path.clone(), false));
            items.len() - 1
        });
        let item = &mut items[i];
        item.pids.push(app.pid);
        item.badge = app.path.as_ref().and_then(|p| snapshot.badges.get(p)).cloned();
    }

    let mut minimized = vec![];
    items.retain_mut(|item| {
        let mut put_away = vec![];
        let mut anywhere = false;
        for w in snapshot.windows.iter().filter(|w| item.pids.contains(&w.pid)) {
            anywhere = true;
            if w.minimized && snapshot.jarred.contains(&w.id) {
                continue;
            }
            if display_of(&w.bounds, displays) == Some(display.id) {
                if w.minimized {
                    put_away.push(w.clone());
                } else {
                    item.active |= snapshot.focused == Some(w.id);
                    item.windows.push(w.clone());
                }
            }
        }
        item.windows.sort_by_key(|w| w.id);
        let adopted = item.running() && !anywhere && display.primary;
        if adopted {
            item.active = snapshot.frontmost.is_some_and(|p| item.pids.contains(&p));
        }
        item.open = adopted || !item.windows.is_empty();
        let shown = item.open || (item.pinned && show_all_pins);
        if !put_away.is_empty() {
            put_away.sort_by_key(|w| w.id);
            minimized.push(Item {
                id: format!("minimized {}", item.key),
                windows: put_away,
                open: true,
                minimized: true,
                active: false,
                // Once is enough.
                badge: item.badge.clone().filter(|_| !shown),
                ..item.clone()
            });
        }
        shown
    });
    items.extend(minimized);
    items
}

/// Puts the buttons of apps in the order that the user has chosen. Apps that are not
/// part of it follow in the order that they had. Minimized windows stay at the end.
pub fn arrange(items: &mut [Item], order: &[String]) {
    let place = |key: &str| order.iter().position(|k| k == key).unwrap_or(usize::MAX);
    items.sort_by_key(|i| (i.minimized, place(&i.key)));
}

/// The order of all apps after one of them was moved on a bar, which now shows them
/// in the order `shown`. It goes no further than it has to, and all others stay in
/// the order that they had, also those that only other bars show.
pub fn reordered(all: &[String], shown: &[String], moved: &str) -> Vec<String> {
    let place = |all: &[String], key: &str| all.iter().position(|k| k == key);
    let mut out = all.to_vec();
    let (Some(from), Some(i)) = (place(all, moved), place(shown, moved)) else { return out };
    let before = shown[..i].iter().rev().find_map(|k| place(all, k)).filter(|p| *p > from);
    let after = shown[i + 1..].iter().find_map(|k| place(all, k)).filter(|p| *p < from);
    if let Some(to) = before.or(after) {
        let key = out.remove(from);
        out.insert(to, key);
    }
    out
}

/// The same buttons, but with one for each window in place of those of apps that
/// have windows here. They stay together, oldest window first.
pub fn split(items: &[Item], focused: Option<WindowId>) -> Vec<Item> {
    // Minimized windows come after the button that their app already has.
    let has_main = |key: &str| items.iter().any(|i| !i.minimized && i.key == key);
    let mut out = vec![];
    for item in items {
        if item.kind != Kind::App || item.windows.is_empty() {
            out.push(item.clone());
            continue;
        }
        let later = item.minimized && has_main(&item.key);
        out.extend(item.windows.iter().enumerate().map(|(i, w)| {
            // A label is one line.
            let title = w.title.as_deref().unwrap_or(&item.name).replace(['\n', '\r', '\t'], " ");
            Item {
                id: format!("window {}", w.id),
                windows: vec![w.clone()],
                active: item.active && focused == Some(w.id),
                badge: item.badge.clone().filter(|_| i == 0),
                label: Some(title),
                extra: later || i > 0,
                ..item.clone()
            }
        }));
    }
    out
}

/// What one bar can show: the usual buttons, and those with labels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Buttons {
    pub combined: Vec<Item>,
    /// One for each window. Empty if windows are always combined.
    pub labeled: Vec<Item>,
}

impl Buttons {
    /// Puts together what a bar can show. `mark` adds what is known about an app
    /// beyond its windows.
    pub fn new(
        apps: Vec<Item>,
        focused: Option<WindowId>,
        combine: Combine,
        warn: bool,
        places: &[Item],
        mut mark: impl FnMut(&mut Item),
    ) -> Self {
        let mut finish = |mut apps: Vec<Item>| {
            apps.iter_mut().for_each(&mut mark);
            furnish(apps, warn, places)
        };
        let labeled = match combine {
            Combine::Always => vec![],
            _ => finish(split(&apps, focused)),
        };
        Self { combined: finish(apps), labeled }
    }

    /// The buttons to show in this row. It depends on nothing that happened
    /// before, so it cannot go back and forth.
    pub fn choose(&self, combine: Combine, row: &Row) -> &[Item] {
        let labels = match combine {
            Combine::Always => false,
            Combine::WhenFull => row.fits(&self.labeled),
            Combine::Never => true,
        };
        if labels { &self.labeled } else { &self.combined }
    }

    /// Whether all buttons fit next to what the row keeps free at its left end,
    /// at least as icons. The buttons matter more, so it goes if they do not.
    pub fn leave_lead(&self, combine: Combine, row: &Row) -> bool {
        let items = if combine == Combine::Never { &self.labeled } else { &self.combined };
        let gap = SEPARATOR * splits(items).len() as f64;
        let icons = row.compact * items.len() as f64;
        row.lead + icons + gap + 2.0 * PADDING <= row.max_width
    }
}

/// The apps in the order of their buttons. One with several buttons counts once.
pub fn app_order(items: &[Item]) -> Vec<String> {
    let mut order: Vec<String> = vec![];
    for item in items.iter().filter(|i| i.movable()) {
        if !order.contains(&item.key) {
            order.push(item.key.clone());
        }
    }
    order
}

/// The buttons that have a separator in front of them: the first minimized one,
/// and the first of the jars, the predefined apps, the folders and the Trash.
pub fn splits(items: &[Item]) -> Vec<usize> {
    let section = |item: &Item| match item.kind {
        Kind::Jar { .. } | Kind::Folder | Kind::Trash { .. } => 2,
        _ if item.beside_folders() => 2,
        _ => i32::from(item.minimized),
    };
    (1..items.len()).filter(|i| section(&items[*i]) != section(&items[i - 1])).collect()
}

/// What a left click on a button does.
#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    /// Not running, or nothing on this monitor: open it the way the Dock does.
    Open,
    Raise(Window),
    Minimize(Window),
    /// Several windows here: let the user pick.
    ChooseWindow,
}

pub fn click(item: &Item, snapshot: &Snapshot) -> Click {
    match item.windows.as_slice() {
        [] => Click::Open,
        [w] if snapshot.focused == Some(w.id) && !w.minimized && w.on_screen => {
            Click::Minimize(w.clone())
        }
        [w] => Click::Raise(w.clone()),
        _ => Click::ChooseWindow,
    }
}

/// How many buttons have a number key.
pub const NUMBERS: usize = 10;

/// The buttons that have a number, in the order of the digits: the first apps
/// among those with a place on the bar. `room` is how many buttons have one.
pub fn numbered(items: &[Item], room: usize) -> Vec<usize> {
    let apps = items.iter().take(room).enumerate().filter(|(_, i)| i.kind == Kind::App);
    apps.map(|(i, _)| i).take(NUMBERS).collect()
}

/// The monitor that the user is working on: that of the focused window, or else
/// the one with the pointer, or else the primary one.
pub fn keyboard_display(
    snapshot: &Snapshot,
    pointer: Option<DisplayId>,
    displays: &[Display],
) -> Option<DisplayId> {
    let focused = snapshot.windows.iter().find(|w| snapshot.focused == Some(w.id));
    focused
        .and_then(|w| display_of(&w.bounds, displays))
        .or(pointer)
        .or_else(|| displays.iter().find(|d| d.primary).map(|d| d.id))
}

/// What a number key did to a window, while snapshots may not show it yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    window: WindowId,
    minimized: bool,
    /// What can still be focused in a snapshot that lags behind: what was
    /// focused before, and what was raised on the way, oldest first.
    behind: Vec<Option<WindowId>>,
}

impl Press {
    /// What to remember about a press that followed `last`, which has to be
    /// ahead of the snapshot.
    pub fn after(click: &Click, last: Option<Press>, snapshot: &Snapshot) -> Option<Press> {
        let (window, minimized) = match click {
            Click::Raise(w) => (w.id, false),
            Click::Minimize(w) => (w.id, true),
            Click::Open | Click::ChooseWindow => return None,
        };
        let mut behind = last.as_ref().map_or_else(Vec::new, |l| l.behind.clone());
        behind.push(snapshot.focused);
        behind.extend(last.map(|l| Some(l.window)));
        if minimized {
            behind.push(Some(window));
        }
        Some(Press { window, minimized, behind })
    }

    /// Whether the snapshot still has to catch up. It does not if it shows the
    /// window in front as wanted, or if the focus went somewhere else.
    pub fn is_ahead_of(&self, snapshot: &Snapshot) -> bool {
        let arrived = !self.minimized && snapshot.focused == Some(self.window);
        !arrived && self.behind.contains(&snapshot.focused)
    }
}

/// The window in front, counting a press that the snapshot does not show yet.
pub fn in_front(snapshot: &Snapshot, last: Option<&Press>) -> Option<WindowId> {
    match last {
        Some(last) if last.minimized => snapshot.focused.filter(|f| *f != last.window),
        Some(last) => Some(last.window),
        None => snapshot.focused,
    }
}

/// What a number key does. It is like a click, except that it goes through the
/// windows of a button one by one instead of asking which one is meant. `last`
/// is the press that the snapshot does not show yet.
pub fn press(item: &Item, snapshot: &Snapshot, last: Option<&Press>) -> Click {
    let windows = item.windows.as_slice();
    if let [] | [_] = windows {
        return match (windows.first(), last) {
            (Some(w), Some(last)) if last.window == w.id && !last.minimized => {
                Click::Minimize(w.clone())
            }
            (Some(w), Some(_)) => Click::Raise(w.clone()),
            _ => click(item, snapshot),
        };
    }
    let focused = in_front(snapshot, last);
    let of_item = |id: WindowId| windows.iter().position(|w| w.id == id);
    let next = match focused.and_then(of_item) {
        Some(i) => (i + 1) % windows.len(),
        None => {
            // The one that was in front last, counting what was just raised.
            let raised = last.into_iter().flat_map(|l| {
                let now = (!l.minimized).then_some(l.window);
                now.into_iter().chain(l.behind.iter().rev().copied().flatten())
            });
            let mut recent = raised.chain(snapshot.front_to_back.iter().copied());
            recent.find_map(of_item).unwrap_or(0)
        }
    };
    Click::Raise(windows[next].clone())
}

const MIN_BUTTON_WIDTH: f64 = 30.0;
/// Space between the outermost buttons and the ends of the bar.
pub const PADDING: f64 = 10.0;
/// Room for a separator between buttons.
pub const SEPARATOR: f64 = 17.0;

/// Button frames within a bar that may be up to `max_width` wide. Buttons are
/// `button_width` wide, or less if they do not all fit. Returns fewer than
/// `count` frames if even the narrowest buttons do not fit. There is room for a
/// separator in front of each of the buttons in `splits`.
pub fn button_frames(
    count: usize,
    splits: &[usize],
    button_width: f64,
    max_width: f64,
    bar_height: f64,
    alignment: Alignment,
) -> Vec<Rect> {
    if count == 0 {
        return vec![];
    }
    let gap = SEPARATOR * splits.len() as f64;
    let available = (max_width - 2.0 * PADDING - gap).max(0.0);
    let width = (available / count as f64).floor().clamp(MIN_BUTTON_WIDTH, button_width);
    let count = count.min((available / width) as usize);
    let start = match alignment {
        Alignment::Left => PADDING,
        Alignment::Center => ((max_width - width * count as f64 - gap) / 2.0).round(),
    };
    (0..count)
        .map(|i| {
            let gap = SEPARATOR * splits.iter().filter(|s| i >= **s).count() as f64;
            Rect::new(start + i as f64 * width + gap, 0.0, width, bar_height)
        })
        .collect()
}

/// Between two icons.
pub const SPACING: f64 = 16.0;
/// No label gets more room for its text than this.
const WIDEST_TEXT: f64 = 110.0;
/// Between an icon and its label.
pub const LABEL_GAP: f64 = 6.0;
/// Narrower text than this is not worth showing.
const SHORTEST_TEXT: f64 = 16.0;
/// With less text than this, windows are better combined.
const READABLE_TEXT: f64 = 64.0;

/// How much room a button has for text. `compact` is the width of a button
/// without any.
pub fn text_room(width: f64, compact: f64) -> Option<f64> {
    Some(width - compact - LABEL_GAP).filter(|room| *room >= SHORTEST_TEXT)
}

/// What the buttons of one bar have to fit into.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    /// The width of a button that only has an icon.
    pub compact: f64,
    pub max_width: f64,
    /// Kept free at the left end, for the statistics.
    pub lead: f64,
    /// Kept free at the right end while there are labels, for slices of windows.
    pub reserve: f64,
    pub height: f64,
    pub alignment: Alignment,
}

impl Row {
    /// How wide each labeled button could be, if there are any.
    fn share(&self, items: &[Item]) -> Option<f64> {
        let labeled = items.iter().filter(|i| i.label.is_some()).count();
        let icons = self.compact * (items.len() - labeled) as f64;
        let gap = SEPARATOR * splits(items).len() as f64;
        let left = self.max_width - 2.0 * PADDING - gap - self.lead - self.reserve - icons;
        (labeled > 0).then(|| (left / labeled as f64).floor())
    }

    /// Whether all labels can be read.
    pub fn fits(&self, items: &[Item]) -> bool {
        let readable = self.compact + LABEL_GAP + READABLE_TEXT;
        self.share(items).is_none_or(|share| share >= readable)
    }

    fn widest(&self) -> f64 {
        self.compact + LABEL_GAP + WIDEST_TEXT
    }

    /// The frames of buttons that are all as narrow as an icon. Centered ones stay in
    /// the middle of the bar until they would reach what is at its left end.
    fn icon_frames(&self, count: usize, splits: &[usize]) -> Vec<Rect> {
        let within = |width: f64, alignment: Alignment| {
            button_frames(count, splits, self.compact, width, self.height, alignment)
        };
        let frames = within(self.max_width, self.alignment);
        if frames.first().is_none_or(|first| first.x >= self.lead + PADDING) {
            return frames;
        }
        let frames = within(self.max_width - self.lead, Alignment::Left);
        frames.into_iter().map(|f| Rect { x: f.x + self.lead, ..f }).collect()
    }

    /// The frames of these buttons. Labeled ones share what the others leave, and
    /// shrink together. Once they are as narrow as an icon, all buttons are
    /// treated the same, as by `button_frames`.
    pub fn frames(&self, items: &[Item]) -> Vec<Rect> {
        let splits = splits(items);
        let Some(share) = self.share(items).filter(|share| *share > self.compact) else {
            return self.icon_frames(items.len(), &splits);
        };
        let width = |item: &Item| match item.label {
            Some(_) => share.min(self.widest()),
            None => self.compact,
        };
        let total: f64 = items.iter().map(width).sum();
        let total = total + SEPARATOR * splits.len() as f64;
        let start = match self.alignment {
            Alignment::Left => self.lead + PADDING,
            Alignment::Center => ((self.max_width - total) / 2.0)
                .round()
                .min(self.max_width - PADDING - self.reserve - total)
                .max(self.lead + PADDING),
        };
        let mut x = start;
        items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                if splits.contains(&i) {
                    x += SEPARATOR;
                }
                let frame = Rect::new(x, 0.0, width(item), self.height);
                x = frame.right();
                frame
            })
            .collect()
    }
}

/// Where slices of windows go: next to each other at the right end of the bar,
/// between `left` and `right`. They are never enlarged, and shrink to fit the
/// height and the room there is. If that is too little to see anything, there are
/// none.
pub fn slice_frames(sizes: &[(f64, f64)], left: f64, right: f64, height: f64) -> Vec<Rect> {
    const SPACE: f64 = 8.0;
    const SMALLEST: f64 = 24.0;
    let fitted: Vec<(f64, f64)> = sizes
        .iter()
        .map(|(w, h)| {
            let scale = (height / h).min(1.0);
            (w * scale, h * scale)
        })
        .collect();
    let spaces = SPACE * sizes.len().saturating_sub(1) as f64;
    let total: f64 = fitted.iter().map(|(w, _)| w).sum();
    let room = right - left - spaces;
    if sizes.is_empty() || room < SMALLEST * sizes.len() as f64 {
        return vec![];
    }
    let squeeze = (room / total).min(1.0);
    let mut x = right - total * squeeze - spaces;
    fitted
        .into_iter()
        .map(|(w, h)| {
            let (w, h) = (w * squeeze, h * squeeze);
            let frame = Rect::new(x, (height - h) / 2.0, w, h);
            x += w + SPACE;
            frame
        })
        .collect()
}

/// Magnification as in the Dock: buttons near the pointer grow, and the others
/// make room.
///
/// Think of the row as a rubber band that is stretched around the pointer. The
/// point under the pointer stays put, so the button being pointed at does not
/// slide away, and nothing jumps when the pointer moves.
#[derive(Clone, Copy, Debug)]
pub struct Magnifier {
    /// Size of the button under the pointer, relative to its normal size.
    pub scale: f64,
    /// The horizontal extent that buttons must not leave.
    pub limits: (f64, f64),
}

/// How far the effect reaches to each side, in buttons.
const REACH: f64 = 2.5;

impl Magnifier {
    pub fn new(scale: f64, max_width: f64) -> Self {
        Self { scale, limits: (PADDING, max_width - PADDING) }
    }

    /// The row as it looks with the pointer at `x`. `strength` runs from 0 to 1
    /// while the effect fades in.
    pub fn apply(&self, frames: &[Rect], x: f64, strength: f64) -> Vec<Rect> {
        if frames.is_empty() {
            return vec![];
        }
        let band = self.band(frames, strength);
        // Next to the row, act as if the pointer was on its end. The end then
        // stays where it is while the effect fades out.
        let left = band.left + band.shift(band.left);
        let right = band.right + band.shift(band.right);
        let x = x.clamp(left, right);
        // The limits may shift the row, so look for the resting position that
        // ends up under the pointer. It moves in step with `focus`.
        let (mut low, mut high) = (x - self.limits.1, x + self.limits.1);
        for _ in 0..40 {
            let focus = (low + high) / 2.0;
            if focus + band.shift(focus) < x { low = focus } else { high = focus }
        }
        band.stretch(frames, (low + high) / 2.0)
    }

    /// Where a button is while the pointer is at its center.
    pub fn settled(&self, frames: &[Rect], index: usize) -> Option<Rect> {
        let center = frames.get(index)?.center().0;
        self.band(frames, 1.0).stretch(frames, center).get(index).copied()
    }

    /// How much room the row needs on each side of where it rests.
    pub fn overflow(&self, button_width: f64) -> f64 {
        (self.scale - 1.0) * REACH * button_width / 2.0
    }

    fn band(&self, frames: &[Rect], strength: f64) -> Band {
        let (left, right) = (frames[0].x, frames[frames.len() - 1].right());
        let reach = REACH * frames[0].w;
        // Stretching adds `gain * reach` to the row. Use what room there is.
        let room = (self.limits.1 - self.limits.0 - (right - left)).max(0.0);
        let gain = ((self.scale - 1.0) * strength).min(room / reach);
        Band { left, right, reach, gain, limits: self.limits }
    }
}

struct Band {
    left: f64,
    right: f64,
    reach: f64,
    gain: f64,
    limits: (f64, f64),
}

impl Band {
    /// How far a point at distance `d` from the focus is pushed away from it:
    /// the integral of `gain * cos²(π/2 * t / reach)`, which falls smoothly to 0.
    fn push(&self, d: f64) -> f64 {
        use std::f64::consts::PI;
        let d = d.clamp(-self.reach, self.reach);
        self.gain * (d / 2.0 + self.reach / (2.0 * PI) * (PI * d / self.reach).sin())
    }

    /// How far the whole row has to move to respect the limits.
    fn shift(&self, focus: f64) -> f64 {
        let left = self.left + self.push(self.left - focus);
        let right = self.right + self.push(self.right - focus);
        (self.limits.0 - left).max(0.0) - (right - self.limits.1).max(0.0)
    }

    fn stretch(&self, frames: &[Rect], focus: f64) -> Vec<Rect> {
        let shift = self.shift(focus);
        let place = |x: f64| x + self.push(x - focus) + shift;
        frames
            .iter()
            .map(|f| Rect { x: place(f.x), w: place(f.right()) - place(f.x), ..*f })
            .collect()
    }
}

/// The first and last of the buttons that move together with the one at `i`: all
/// of one pinned app.
fn group(items: &[Item], i: usize) -> (usize, usize) {
    let same = |j: &usize| items[*j].movable() && items[*j].key == items[i].key;
    let first = (0..i).rev().take_while(same).last().unwrap_or(i);
    let last = (i + 1..items.len()).take_while(same).last().unwrap_or(i);
    (first, last)
}

/// Where an app lands when the button at `from` is dragged so that its center is
/// at `x`. Only other apps can be displaced, and the buttons of one app stay
/// together.
pub fn drop_index(frames: &[Rect], items: &[Item], from: usize, x: f64) -> usize {
    let (first, last) = group(items, from);
    // There may be no room for all of them.
    let count = items.len().min(frames.len());
    // Where the outermost buttons of the group would be centered.
    let leading = x - (frames[from].x - frames[first].x);
    let trailing = x + (frames[last.min(count - 1)].x - frames[from].x);
    let middle = |(a, b): (usize, usize)| f64::midpoint(frames[a].x, frames[b].right());
    let mut start = first;
    while start > 0 && items[start - 1].movable() {
        let other = group(items, start - 1);
        if leading >= middle(other) {
            break;
        }
        start = other.0;
    }
    if start == first {
        let mut end = last;
        while end + 1 < count && items[end + 1].movable() {
            let other = group(items, end + 1);
            if other.1 >= count || trailing <= middle(other) {
                break;
            }
            start += other.1 - other.0 + 1;
            end = other.1;
        }
    }
    start + (from - first)
}

/// The button of another app at `x`, which `item` would be paired with if it was
/// let go there. The apps of one bar can also be put in another order (`reorders`),
/// so only the middle of a button counts there.
pub fn mate(frames: &[Rect], items: &[Item], item: &Item, x: f64, reorders: bool) -> Option<usize> {
    let i = frames.iter().position(|f| x >= f.x && x < f.right())?;
    let other = items.get(i)?;
    let edge = if reorders && item.movable() && other.movable() { 0.25 } else { 0.0 };
    let middle = frames[i].inset(frames[i].w * edge, 0.0);
    let apps = item.kind == Kind::App && other.kind == Kind::App && item.key != other.key;
    (apps && x >= middle.x && x < middle.right()).then_some(i)
}

/// Moves the button at `from` to `to`, together with the others of its app.
pub fn move_app(items: &mut [Item], from: usize, to: usize) {
    let (first, last) = group(items, from);
    let size = last - first + 1;
    if to > from {
        items[first..=last + (to - from)].rotate_left(size);
    } else {
        items[first - (from - to)..=last].rotate_right(size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::App;

    const BUTTON_WIDTH: f64 = 44.0;

    fn displays() -> Vec<Display> {
        let d = |id, x, primary| Display {
            id,
            name: format!("d{id}"),
            primary,
            bounds: Rect::new(x, 0.0, 1920.0, 1080.0),
        };
        vec![d(1, 0.0, true), d(2, 1920.0, false)]
    }

    fn app(pid: Pid, key: &str) -> App {
        App {
            pid,
            key: key.into(),
            name: key.into(),
            path: Some(format!("/{key}")),
            hidden: false,
            launching: false,
        }
    }

    fn window(id: u32, pid: Pid, x: f64) -> Window {
        Window {
            id,
            pid,
            title: None,
            bounds: Rect::new(x, 100.0, 800.0, 600.0),
            minimized: false,
            on_screen: true,
            tabs: 0,
        }
    }

    fn pin(key: &str) -> Pin {
        Pin { key: key.into(), name: key.into(), path: None }
    }

    fn keys(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.key.as_str()).collect()
    }

    #[test]
    fn slices_line_up_at_the_right_end() {
        assert!(slice_frames(&[], 0.0, 500.0, 40.0).is_empty());
        let two = slice_frames(&[(200.0, 20.0), (100.0, 80.0)], 0.0, 500.0, 40.0);
        assert_eq!(two[0], Rect::new(242.0, 10.0, 200.0, 20.0), "not enlarged");
        assert_eq!(two[1], Rect::new(450.0, 0.0, 50.0, 40.0), "shrunk to the height");
    }

    #[test]
    fn slices_share_what_room_there_is() {
        let two = slice_frames(&[(300.0, 40.0), (100.0, 40.0)], 292.0, 500.0, 40.0);
        assert_eq!((two[0].x, two[0].w, two[0].h), (292.0, 150.0, 20.0));
        assert_eq!((two[1].right(), two[1].w), (500.0, 50.0));
        assert!(slice_frames(&[(300.0, 40.0), (100.0, 40.0)], 450.0, 500.0, 40.0).is_empty());
        assert!(slice_frames(&[(300.0, 40.0)], 600.0, 500.0, 40.0).is_empty());
    }

    #[test]
    fn window_belongs_to_the_display_showing_most_of_it() {
        let d = displays();
        assert_eq!(display_of(&Rect::new(1500.0, 0.0, 800.0, 500.0), &d), Some(1));
        assert_eq!(display_of(&Rect::new(1600.0, 0.0, 800.0, 500.0), &d), Some(2));
        assert_eq!(display_of(&Rect::new(5000.0, 0.0, 800.0, 500.0), &d), Some(2));
        assert_eq!(display_of(&Rect::new(0.0, 0.0, 1.0, 1.0), &[]), None);
    }

    #[test]
    fn each_bar_shows_only_its_own_windows() {
        let d = displays();
        let s = Snapshot {
            apps: vec![app(1, "left"), app(2, "right"), app(3, "both")],
            windows: vec![
                window(10, 1, 0.0),
                window(20, 2, 2000.0),
                window(31, 3, 2000.0),
                window(30, 3, 0.0),
            ],
            focused: Some(31),
            ..Default::default()
        };
        let one = items_for(&d[0], &d, &s, &[], PinsOn::AllMonitors);
        let two = items_for(&d[1], &d, &s, &[], PinsOn::AllMonitors);
        assert_eq!(keys(&one), ["left", "both"]);
        assert_eq!(keys(&two), ["right", "both"]);
        assert!(!one[1].active, "focus is on the other monitor");
        assert!(two[1].active);
        assert_eq!(two[1].windows.len(), 1);
    }

    #[test]
    fn windowless_apps_live_on_the_primary_bar() {
        let d = displays();
        let s = Snapshot { apps: vec![app(1, "finder")], frontmost: Some(1), ..Default::default() };
        let one = items_for(&d[0], &d, &s, &[], PinsOn::AllMonitors);
        assert_eq!(keys(&one), ["finder"]);
        assert!(one[0].active && one[0].open);
        assert!(items_for(&d[1], &d, &s, &[], PinsOn::AllMonitors).is_empty());
        let pinned = items_for(&d[1], &d, &s, &[pin("finder")], PinsOn::AllMonitors);
        assert!(pinned[0].running() && !pinned[0].open && !pinned[0].active);
    }

    #[test]
    fn pins_come_first_and_merge_with_the_running_app() {
        let d = displays();
        let s = Snapshot {
            apps: vec![app(1, "x"), app(2, "b"), app(3, "b")],
            windows: vec![window(1, 1, 0.0), window(2, 2, 0.0), window(3, 3, 0.0)],
            ..Default::default()
        };
        let pins = [pin("a"), pin("b")];
        let one = items_for(&d[0], &d, &s, &pins, PinsOn::PrimaryMonitor);
        assert_eq!(keys(&one), ["a", "b", "x"]);
        assert!(!one[0].running());
        assert_eq!(one[1].pids, [2, 3]);
        assert_eq!(one[1].windows.len(), 2);
        assert!(items_for(&d[1], &d, &s, &pins, PinsOn::PrimaryMonitor).is_empty());
        assert_eq!(keys(&items_for(&d[1], &d, &s, &pins, PinsOn::AllMonitors)), ["a", "b"]);
    }

    #[test]
    fn minimized_windows_get_their_own_buttons_at_the_end() {
        let d = displays();
        let away = |id, pid, x| Window { minimized: true, on_screen: false, ..window(id, pid, x) };
        let mut s = Snapshot {
            apps: vec![app(1, "pin"), app(2, "gone"), app(3, "both")],
            windows: vec![
                away(1, 1, 0.0),
                away(2, 2, 0.0),
                window(3, 3, 0.0),
                away(5, 3, 0.0),
                away(4, 3, 0.0),
                away(6, 2, 2000.0),
            ],
            ..Default::default()
        };
        s.badges.insert("/gone".into(), "1".into());
        s.badges.insert("/both".into(), "2".into());
        let one = items_for(&d[0], &d, &s, &[pin("pin")], PinsOn::PrimaryMonitor);
        assert_eq!(keys(&one), ["pin", "both", "pin", "gone", "both"]);
        assert_eq!(splits(&one), [2]);
        let ids: std::collections::HashSet<_> = one.iter().map(|i| &i.id).collect();
        assert_eq!(ids.len(), 5);
        assert_eq!(one[1].windows, [s.windows[2].clone()]);
        assert_eq!(one[4].windows.iter().map(|w| w.id).collect::<Vec<_>>(), [4, 5]);
        assert_eq!(one[3].badge.as_deref(), Some("1"));
        assert!(one[1].badge.is_some() && one[4].badge.is_none());
        assert!(one[0].movable() && one[1].movable() && !one[2].movable());
        assert_eq!(click(&one[0], &s), Click::Open);
        assert_eq!(click(&one[3], &s), Click::Raise(s.windows[1].clone()));
        assert_eq!(click(&one[4], &s), Click::ChooseWindow);
        let two = items_for(&d[1], &d, &s, &[pin("pin")], PinsOn::PrimaryMonitor);
        assert_eq!(keys(&two), ["gone"]);
        // Windows in a jar only show there, and their app does not look windowless.
        // A window that came out on its own shows again.
        s.jarred = [1, 2, 3, 6].into();
        let one = items_for(&d[0], &d, &s, &[pin("pin")], PinsOn::PrimaryMonitor);
        assert_eq!(keys(&one), ["pin", "both", "both"]);
        assert!(one[0].running() && !one[0].open);
        assert!(splits(&two).is_empty(), "nothing to separate from");
    }

    #[test]
    fn other_buttons_go_around_the_apps() {
        let d = displays();
        let mut s = Snapshot {
            apps: vec![app(1, "a")],
            windows: vec![window(1, 1, 0.0)],
            ..Default::default()
        };
        let places = [Item::folder("/tmp", "tmp"), Item::trash(true)];
        let items = |s: &Snapshot, warn| {
            let apps = items_for(&d[0], &d, s, &[pin("p")], PinsOn::AllMonitors);
            furnish(apps, warn, &places)
        };
        let calm = items(&s, false);
        let ids: Vec<&str> = calm.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["macstart launcher", "p", "a", "folder /tmp", "macstart trash"]);
        assert_eq!(splits(&calm), [3]);
        assert_eq!(items(&s, true)[1].kind, Kind::Warning);
        s.windows.push(Window { minimized: true, ..window(2, 1, 0.0) });
        assert_eq!(splits(&items(&s, false)), [3, 4], "one more for minimized windows");
        // Pins cannot be dragged past the launcher.
        let frames = button_frames(5, &[3], BUTTON_WIDTH, 1000.0, 48.0, Alignment::Left);
        assert_eq!(drop_index(&frames, &calm, 1, -100.0), 1);
        assert!(!calm[0].movable() && !calm[3].movable());
    }

    #[test]
    fn pinned_predefined_apps_sit_between_the_jars_and_the_folders() {
        const PHOTOS: &str = "com.apple.Photos";
        let d = displays();
        let s = Snapshot {
            apps: vec![app(1, "a"), app(2, PHOTOS)],
            windows: vec![
                window(1, 1, 0.0),
                window(2, 2, 0.0),
                window(3, 2, 0.0),
                Window { minimized: true, ..window(4, 2, 0.0) },
            ],
            ..Default::default()
        };
        let places =
            [Item::jar(1, false, "j", vec![]), Item::folder("/tmp", "tmp"), Item::trash(true)];
        let bar = |pins: &[Pin], combine| {
            let apps = items_for(&d[0], &d, &s, pins, PinsOn::AllMonitors);
            let buttons = Buttons::new(apps, None, combine, false, &places, |_| {});
            if combine == Combine::Never { buttons.labeled } else { buttons.combined }
        };
        let pins = [pin("p"), pin(PHOTOS), pin("q")];
        let items = bar(&pins, Combine::Always);
        let minimized = format!("minimized {PHOTOS}");
        assert_eq!(
            ids(&items)[1..],
            ["p", "q", "a", &minimized, "jar 1", PHOTOS, "folder /tmp", "macstart trash"]
        );
        assert_eq!(splits(&items), [4, 5], "they share the section of the folders");
        assert!(items[6].open && !items[6].movable());
        assert_eq!(app_order(&items), ["p", "q", "a"], "Photos has a fixed place");
        let labeled = bar(&pins, Combine::Never);
        assert_eq!(ids(&labeled)[5..8], ["jar 1", "window 2", "window 3"]);
        assert_eq!(splits(&labeled), [4, 5]);
        // Without a pin it is an app like any other.
        assert_eq!(ids(&bar(&[], Combine::Always))[1..3], ["a", PHOTOS]);
    }

    #[test]
    fn separator_takes_room_between_the_buttons() {
        let f = |n, w| button_frames(n, &[2], BUTTON_WIDTH, w, 48.0, Alignment::Center);
        let three = f(3, 1000.0);
        assert_eq!(three[0].right(), three[1].x);
        assert_eq!(three[1].right() + SEPARATOR, three[2].x);
        assert!((three[0].x - (1000.0 - three[2].right())).abs() <= 1.0, "centered");
        assert!(f(25, 1000.0)[24].right() <= 1000.0 - PADDING);
    }

    #[test]
    fn clicks_follow_the_windows_rules() {
        let d = displays();
        let mut s = Snapshot {
            apps: vec![app(1, "a")],
            windows: vec![window(1, 1, 0.0)],
            focused: Some(1),
            ..Default::default()
        };
        let item = |s: &Snapshot| items_for(&d[0], &d, s, &[], PinsOn::AllMonitors).remove(0);
        assert_eq!(click(&item(&s), &s), Click::Minimize(s.windows[0].clone()));
        s.focused = None;
        assert_eq!(click(&item(&s), &s), Click::Raise(s.windows[0].clone()));
        s.windows.push(window(2, 1, 50.0));
        assert_eq!(click(&item(&s), &s), Click::ChooseWindow);
        s.windows.clear();
        assert_eq!(click(&item(&s), &s), Click::Open);
    }

    #[test]
    fn numbers_go_to_the_apps_that_have_room_up_to_ten() {
        let mut items = vec![Item::launcher(), Item::warning()];
        items.extend((0..12).map(|i| Item::new(&format!("a{i}"), "a", None, true)));
        items.insert(4, Item::jar(1, false, "j", vec![]));
        items.push(Item::folder("/f", "f"));
        items.push(Item::trash(false));
        assert_eq!(numbered(&items, items.len()), [2, 3, 5, 6, 7, 8, 9, 10, 11, 12]);
        assert_eq!(numbered(&items, 6), [2, 3, 5], "the rest has no room");
        assert!(numbered(&items, 0).is_empty());
    }

    #[test]
    fn every_labeled_window_and_minimized_button_has_its_own_number() {
        let (mut snapshot, _) = several(&[]);
        snapshot.windows[3].minimized = true;
        let d = displays();
        let apps = items_for(&d[0], &d, &snapshot, &[], PinsOn::AllMonitors);
        assert_eq!(apps.len(), 2, "one for each app");
        let split = furnish(split(&apps, None), false, &[Item::trash(false)]);
        assert!(split.iter().any(|i| i.minimized));
        assert_eq!(numbered(&split, split.len()), [1, 2, 3, 4]);
    }

    #[test]
    fn the_keys_are_for_the_bar_the_user_works_on() {
        let s = Snapshot {
            windows: vec![window(7, 1, 2000.0)],
            focused: Some(7),
            ..Default::default()
        };
        let idle = Snapshot::default();
        assert_eq!(keyboard_display(&s, Some(1), &displays()), Some(2));
        assert_eq!(keyboard_display(&idle, Some(2), &displays()), Some(2));
        assert_eq!(keyboard_display(&idle, None, &displays()), Some(1));
        assert_eq!(keyboard_display(&idle, None, &[]), None);
    }

    /// A button with these windows, and a snapshot with them on screen.
    fn button(ids: &[WindowId], focused: Option<WindowId>) -> (Item, Snapshot) {
        let mut item = Item::new("a", "a", None, false);
        item.windows = ids.iter().map(|id| window(*id, 1, 0.0)).collect();
        let snapshot = Snapshot {
            windows: item.windows.clone(),
            front_to_back: ids.to_vec(),
            focused,
            ..Default::default()
        };
        (item, snapshot)
    }

    /// Presses the key of a button several times before the snapshot changes,
    /// and tells what happened each time.
    fn presses(item: &Item, snapshot: &Snapshot, times: usize) -> Vec<(char, WindowId)> {
        let mut last: Option<Press> = None;
        (0..times)
            .map(|_| {
                let held = last.take().filter(|p| p.is_ahead_of(snapshot));
                let click = press(item, snapshot, held.as_ref());
                last = Press::after(&click, held, snapshot);
                match click {
                    Click::Raise(w) => ('r', w.id),
                    Click::Minimize(w) => ('m', w.id),
                    Click::Open => ('o', 0),
                    Click::ChooseWindow => panic!("a key never asks"),
                }
            })
            .collect()
    }

    #[test]
    fn a_key_opens_raises_and_minimizes_like_a_click() {
        let (none, s) = button(&[], None);
        assert_eq!(press(&none, &s, None), Click::Open);
        let (one, s) = button(&[1], Some(9));
        assert_eq!(presses(&one, &s, 4), [('r', 1), ('m', 1), ('r', 1), ('m', 1)]);
        let (one, s) = button(&[1], Some(1));
        assert_eq!(presses(&one, &s, 3), [('m', 1), ('r', 1), ('m', 1)]);
    }

    #[test]
    fn a_key_raises_the_window_that_was_in_front_last_and_then_goes_round() {
        let (item, mut s) = button(&[1, 2, 3], Some(9));
        s.front_to_back = vec![9, 2, 3, 1];
        assert_eq!(presses(&item, &s, 4), [('r', 2), ('r', 3), ('r', 1), ('r', 2)]);
        s.focused = Some(3);
        assert_eq!(press(&item, &s, None), Click::Raise(item.windows[0].clone()));
    }

    #[test]
    fn the_snapshot_catches_up_with_the_presses_one_by_one() {
        let (item, mut s) = button(&[1, 2, 3], Some(9));
        let raise = |i: usize| Click::Raise(item.windows[i].clone());
        let first = Press::after(&raise(0), None, &s).unwrap();
        let second = Press::after(&raise(1), Some(first), &s).unwrap();
        s.focused = Some(1);
        assert!(second.is_ahead_of(&s), "only the first press shows");
        assert_eq!(press(&item, &s, Some(&second)), raise(2));
        s.focused = Some(2);
        assert!(!second.is_ahead_of(&s), "both show");
        s.focused = Some(3);
        assert!(!second.is_ahead_of(&s), "the user did something else");
    }

    #[test]
    fn a_window_that_was_just_raised_counts_as_the_one_in_front_last() {
        let (item, s) = button(&[1, 2], Some(9));
        let (other, _) = button(&[5], None);
        let raised = Press::after(&Click::Raise(item.windows[1].clone()), None, &s);
        let away = press(&other, &s, raised.as_ref());
        let away = Press::after(&away, raised, &s);
        assert_eq!(press(&item, &s, away.as_ref()), Click::Raise(item.windows[1].clone()));
    }

    #[test]
    fn buttons_center_then_shrink_then_overflow() {
        let f = |n, w| button_frames(n, &[], BUTTON_WIDTH, w, 48.0, Alignment::Center);
        assert_eq!(f(3, 1000.0)[1].center().0, 500.0);
        let shrunk = f(25, 1000.0);
        assert_eq!(shrunk.len(), 25);
        assert!(shrunk[0].w < BUTTON_WIDTH);
        assert!(shrunk[0].x >= PADDING && shrunk[24].right() <= 1000.0 - PADDING);
        let overflow = f(100, 1000.0);
        assert!(overflow.len() < 100 && overflow.last().unwrap().right() <= 1000.0 - PADDING);
        assert!(f(0, 1000.0).is_empty() && f(5, 30.0).is_empty());
        let left = button_frames(2, &[], BUTTON_WIDTH, 1000.0, 48.0, Alignment::Left);
        assert_eq!(left[0].x, PADDING);
    }

    #[test]
    fn dragging_moves_apps_only_among_apps() {
        let d = displays();
        let s = Snapshot {
            apps: vec![app(1, "x")],
            windows: vec![window(1, 1, 0.0)],
            ..Default::default()
        };
        let items = items_for(&d[0], &d, &s, &[pin("a"), pin("b"), pin("c")], PinsOn::AllMonitors);
        let frames = button_frames(4, &[], BUTTON_WIDTH, 1000.0, 48.0, Alignment::Left);
        assert_eq!(drop_index(&frames, &items, 0, frames[2].center().0 + 1.0), 2);
        assert_eq!(drop_index(&frames, &items, 0, 9999.0), 3, "also past one that just runs");
        assert_eq!(drop_index(&frames, &items, 3, 0.0), 0, "and the other way round");
        assert_eq!(drop_index(&frames, &items, 1, frames[1].center().0 + 5.0), 1);
        let items = furnish(items, false, &[Item::trash(false)]);
        let frames = button_frames(6, &[], BUTTON_WIDTH, 1000.0, 48.0, Alignment::Left);
        assert_eq!(drop_index(&frames, &items, 2, 0.0), 1, "the launcher stays first");
        assert_eq!(drop_index(&frames, &items, 2, 9999.0), 4, "and the Trash last");
    }

    #[test]
    fn apps_keep_the_order_that_the_user_has_chosen() {
        let d = displays();
        let strings = |keys: &[&str]| -> Vec<String> { keys.iter().map(|k| (*k).into()).collect() };
        let minimized = Window { minimized: true, ..window(4, 1, 0.0) };
        let s = Snapshot {
            apps: vec![app(1, "x"), app(2, "y"), app(3, "z")],
            windows: vec![window(1, 1, 0.0), window(2, 2, 0.0), window(3, 3, 0.0), minimized],
            ..Default::default()
        };
        let order = |order: &[&str]| {
            let mut items = items_for(&d[0], &d, &s, &[pin("a"), pin("b")], PinsOn::AllMonitors);
            arrange(&mut items, &strings(order));
            items.into_iter().map(|i| i.id).collect::<Vec<_>>()
        };
        assert_eq!(order(&[]), ["a", "b", "x", "y", "z", "minimized x"], "as before");
        assert_eq!(order(&["y", "a", "gone", "x"]), ["y", "a", "x", "b", "z", "minimized x"]);

        // The bar shows neither q nor r, and w has just quit.
        let all = strings(&["a", "q", "x", "r", "y"]);
        let after = |shown: &[&str], moved| reordered(&all, &strings(shown), moved);
        assert_eq!(after(&["y", "w", "a", "x"], "y"), ["y", "a", "q", "x", "r"]);
        assert_eq!(after(&["a", "y", "x"], "y"), ["a", "q", "y", "x", "r"]);
        assert_eq!(after(&["x", "w", "a", "y"], "a"), ["q", "x", "a", "r", "y"]);
        assert_eq!(after(&["x", "y", "a"], "a"), ["q", "x", "r", "y", "a"]);
        assert_eq!(after(&["a", "x", "y"], "x"), all, "it came back to its place");
        assert_eq!(after(&["a", "x", "y"], "w"), all);
    }

    #[test]
    fn every_other_app_can_be_displaced_by_one_step() {
        let d = displays();
        let s = Snapshot::default();
        let items = items_for(&d[0], &d, &s, &[pin("a"), pin("b")], PinsOn::AllMonitors);
        let frames = button_frames(2, &[], BUTTON_WIDTH, 1000.0, 48.0, Alignment::Left);
        // Up to the middle half of the other button nothing moves, then it is a
        // pair, and after that they trade places.
        let at = |share: f64| {
            let x = frames[1].x + share * frames[1].w;
            (mate(&frames, &items, &items[0], x, true), drop_index(&frames, &items, 0, x))
        };
        assert_eq!((at(0.2), at(0.4).0, at(0.6).0), ((None, 0), Some(1), Some(1)));
        assert_eq!(at(0.8), (None, 1));
    }

    #[test]
    fn an_icon_let_go_on_another_app_is_paired_and_between_apps_it_is_moved() {
        let d = displays();
        let s = Snapshot {
            apps: vec![app(1, "x"), app(2, "y")],
            windows: vec![window(1, 1, 0.0), window(2, 2, 0.0)],
            ..Default::default()
        };
        let apps = items_for(&d[0], &d, &s, &[pin("a"), pin("b")], PinsOn::AllMonitors);
        let items = furnish(apps, false, &[Item::trash(false)]);
        assert_eq!(keys(&items), ["", "a", "b", "x", "y", ""]);
        let frames = button_frames(6, &[], 40.0, 1000.0, 48.0, Alignment::Left);
        let at = |i: usize, share: f64| frames[i].x + share * frames[i].w;
        let mate = |from: usize, x, here| mate(&frames, &items, &items[from], x, here);
        assert_eq!(mate(1, at(2, 0.5), true), Some(2));
        assert_eq!((mate(1, at(2, 0.1), true), mate(1, at(2, 0.9), true)), (None, None));
        assert_eq!(mate(1, at(2, 0.1), false), Some(2), "it comes from another bar");
        assert_eq!(mate(3, at(4, 0.1), true), None, "running apps have an order, too");
        assert_eq!(mate(3, at(1, 0.5), true), Some(1));
        assert_eq!(mate(3, at(3, 0.5), true), None, "itself");
        assert_eq!((mate(3, at(0, 0.5), true), mate(3, at(5, 0.5), true)), (None, None));
        assert_eq!(mate(3, 999.0, true), None);
    }

    /// An app with three windows and one with a single window, both pinned or
    /// not, on the first monitor.
    fn several(pins: &[Pin]) -> (Snapshot, Vec<Item>) {
        let d = displays();
        let titled =
            |id, pid, title: &str| Window { title: Some(title.into()), ..window(id, pid, 0.0) };
        let mut s = Snapshot {
            apps: vec![app(1, "a"), app(2, "b")],
            windows: vec![
                titled(7, 1, "third"),
                titled(3, 1, "first\nline"),
                window(5, 1, 0.0),
                window(4, 2, 0.0),
            ],
            focused: Some(5),
            ..Default::default()
        };
        s.badges.insert("/a".into(), "2".into());
        let items = items_for(&d[0], &d, &s, pins, PinsOn::AllMonitors);
        (s, items)
    }

    fn ids(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    fn row(max_width: f64, alignment: Alignment) -> Row {
        Row { compact: 44.0, max_width, lead: 0.0, reserve: 0.0, height: 48.0, alignment }
    }

    #[test]
    fn each_window_gets_a_labeled_button_at_its_apps_place() {
        let (s, combined) = several(&[pin("a"), pin("away")]);
        let items = split(&furnish(combined, false, &[Item::trash(false)]), s.focused);
        let expected = [
            "macstart launcher",
            "window 3",
            "window 5",
            "window 7",
            "away",
            "window 4",
            "macstart trash",
        ];
        assert_eq!(ids(&items), expected, "oldest first, where the app was");
        let labels: Vec<_> = items.iter().map(|i| i.label.as_deref()).collect();
        let expected = [None, Some("first line"), Some("a"), Some("third"), None, Some("b"), None];
        assert_eq!(labels, expected, "one line, and the app's name without a title");
        assert!(items[1..4].iter().all(|i| i.windows.len() == 1 && i.key == "a" && i.pinned));
        assert_eq!(
            items.iter().filter(|i| i.active).map(|i| &i.id).collect::<Vec<_>>(),
            ["window 5"]
        );
        let badges: Vec<_> = items.iter().filter(|i| i.badge.is_some()).map(|i| &i.id).collect();
        assert_eq!(badges, ["window 3"]);
        assert_eq!(items.iter().filter(|i| i.extra).count(), 2);
        assert_eq!(click(&items[2], &s), Click::Minimize(s.windows[2].clone()));
        assert_eq!(click(&items[1], &s), Click::Raise(s.windows[1].clone()));
    }

    #[test]
    fn minimized_windows_are_split_after_the_separator_and_keep_their_ids() {
        let d = displays();
        let (mut s, before) = several(&[]);
        let before = split(&before, s.focused);
        for w in &mut s.windows[..2] {
            w.minimized = true;
        }
        let items = split(&items_for(&d[0], &d, &s, &[], PinsOn::AllMonitors), s.focused);
        assert_eq!(ids(&items), ["window 5", "window 4", "window 3", "window 7"]);
        assert_eq!(splits(&items), [2]);
        assert!(items[2].minimized && items[2].label.is_some() && !items[2].movable());
        assert!(items[2].extra && items[2].badge.is_none(), "the app has a button before");
        let mut now = ids(&items);
        let mut then = ids(&before);
        now.sort_unstable();
        then.sort_unstable();
        assert_eq!(now, then);
        // With all of them minimized, the first one stands for the app.
        s.windows.iter_mut().for_each(|w| w.minimized = true);
        let items = split(&items_for(&d[0], &d, &s, &[], PinsOn::AllMonitors), s.focused);
        assert_eq!(items.iter().filter(|i| !i.extra).count(), 2);
        assert_eq!(items[0].badge.as_deref(), Some("2"));
    }

    #[test]
    fn a_button_counts_the_tabs_and_windows_behind_it() {
        let d = displays();
        let tabs = |tabs, w| Window { tabs, ..w };
        let mut s = Snapshot {
            apps: vec![app(1, "browser"), app(2, "editor"), app(3, "single")],
            windows: vec![
                tabs(12, window(1, 1, 0.0)),
                tabs(1, window(2, 1, 0.0)),
                tabs(5, window(3, 1, 2000.0)),
                window(4, 2, 0.0),
                window(5, 2, 0.0),
                window(6, 3, 0.0),
            ],
            ..Default::default()
        };
        let counts = |items: &[Item]| items.iter().map(Item::count).collect::<Vec<_>>();
        let one = items_for(&d[0], &d, &s, &[pin("p")], PinsOn::AllMonitors);
        assert_eq!(counts(&one), [None, Some(13), Some(2), None], "a single one is no news");
        let two = items_for(&d[1], &d, &s, &[], PinsOn::AllMonitors);
        assert_eq!(counts(&two), [Some(5)], "only what is on this monitor");
        let labeled = split(&one, None);
        assert_eq!(counts(&labeled), [None, Some(12), None, None, None, None]);
        s.windows[0].minimized = true;
        let one = items_for(&d[0], &d, &s, &[], PinsOn::AllMonitors);
        assert_eq!(counts(&one), [None, Some(2), None, Some(12)], "minimized ones are apart");
    }

    #[test]
    fn apps_without_windows_stay_icons() {
        let d = displays();
        let s = Snapshot { apps: vec![app(1, "finder")], frontmost: Some(1), ..Default::default() };
        let items = items_for(&d[0], &d, &s, &[pin("p")], PinsOn::AllMonitors);
        assert_eq!(split(&items, None), items);
    }

    #[test]
    fn windows_are_combined_when_labels_could_not_be_read() {
        let (s, apps) = several(&[]);
        let buttons = |combine| Buttons::new(apps.clone(), s.focused, combine, false, &[], |_| {});
        let full = buttons(Combine::WhenFull);
        // Four labels of at least 114, one icon and the padding.
        let enough = 4.0 * 114.0 + 44.0 + 2.0 * PADDING;
        let choose = |width| full.choose(Combine::WhenFull, &row(width, Alignment::Center)).len();
        assert_eq!((choose(enough), choose(enough - 1.0)), (5, 3));
        let narrow = row(200.0, Alignment::Center);
        assert_eq!(buttons(Combine::Never).choose(Combine::Never, &narrow).len(), 5);
        let always = buttons(Combine::Always);
        assert!(always.labeled.is_empty());
        assert_eq!(always.choose(Combine::Always, &row(5000.0, Alignment::Center)).len(), 3);
        // Slices of windows take room, too.
        let slices = Row { reserve: 1.0, ..row(enough, Alignment::Center) };
        assert_eq!(full.choose(Combine::WhenFull, &slices).len(), 3);
    }

    #[test]
    fn marks_are_added_to_every_button_of_both_kinds() {
        let (s, apps) = several(&[]);
        let buttons = Buttons::new(apps, s.focused, Combine::Never, false, &[], |item| {
            item.watched = item.windows.iter().any(|w| w.id == 7);
        });
        let watched = |items: &[Item]| -> Vec<String> {
            items.iter().filter(|i| i.watched).map(|i| i.id.clone()).collect()
        };
        assert_eq!(watched(&buttons.combined), ["a"]);
        assert_eq!(watched(&buttons.labeled), ["window 7"]);
    }

    #[test]
    fn labeled_buttons_share_what_the_icons_leave() {
        let (s, apps) = several(&[pin("a"), pin("away")]);
        let places = [Item::trash(false)];
        let items = Buttons::new(apps, s.focused, Combine::Never, false, &places, |_| {}).labeled;
        for alignment in [Alignment::Left, Alignment::Center] {
            let mut last = 0.0;
            for width in 0..1500 {
                let max = f64::from(width);
                let frames = row(max, alignment).frames(&items);
                for pair in frames.windows(2) {
                    assert!(pair[0].right() <= pair[1].x + 1e-9, "overlap at {max}");
                }
                if let (Some(first), Some(end)) = (frames.first(), frames.last()) {
                    assert!(
                        first.x >= PADDING - 0.5 && end.right() <= max - PADDING + 0.5,
                        "{max}"
                    );
                }
                assert!(frames.iter().all(|f| f.w <= 160.0), "{max}");
                if frames.len() == items.len() {
                    let labeled: Vec<f64> = frames
                        .iter()
                        .zip(&items)
                        .filter(|(_, i)| i.label.is_some())
                        .map(|(f, _)| f.w)
                        .collect();
                    assert!(labeled.iter().all(|w| *w == labeled[0]), "evenly at {max}");
                    assert!(labeled[0] >= last, "they only grow with the bar");
                    last = labeled[0];
                    for (f, i) in frames.iter().zip(&items) {
                        assert!(i.label.is_some() || f.w <= 44.0);
                    }
                }
            }
        }
        let wide = row(1400.0, Alignment::Center).frames(&items);
        assert_eq!((wide[0].w, wide[1].w), (44.0, 160.0));
        assert!((wide[0].x - (1400.0 - wide[6].right())).abs() <= 1.0, "centered");
        assert_eq!(wide[5].right() + SEPARATOR, wide[6].x);
        assert_eq!(row(1400.0, Alignment::Left).frames(&items)[0].x, PADDING);
        assert!(row(150.0, Alignment::Left).frames(&items).len() < items.len(), "overflow");
    }

    #[test]
    fn labeled_buttons_leave_the_reserved_end_free() {
        let (s, apps) = several(&[]);
        let items = split(&apps, s.focused);
        for max_width in [600.0, 760.0, 1200.0] {
            for alignment in [Alignment::Left, Alignment::Center] {
                let row = Row { reserve: 200.0, ..row(max_width, alignment) };
                let end = row.frames(&items).last().unwrap().right();
                assert!(end <= max_width - PADDING - 200.0 + 0.5, "{max_width}: {end}");
            }
        }
    }

    #[test]
    fn icons_make_way_for_what_is_at_the_left_end() {
        let items = vec![Item::trash(false); 6];
        // The icons take 264, so they start at 368 in the middle.
        let first = |lead, max_width, alignment| {
            let frames = Row { lead, ..row(max_width, alignment) }.frames(&items);
            assert_eq!(frames.len(), 6);
            assert!(frames[5].right() <= max_width - PADDING);
            frames[0].x
        };
        assert_eq!(first(150.0, 1000.0, Alignment::Center), 368.0, "it does not reach them");
        assert_eq!(first(400.0, 1000.0, Alignment::Center), 410.0);
        assert_eq!(first(150.0, 1000.0, Alignment::Left), 160.0);
        assert_eq!(first(150.0, 400.0, Alignment::Center), 160.0, "they shrink");
    }

    #[test]
    fn labels_make_way_for_what_is_at_the_left_end() {
        let (s, apps) = several(&[]);
        let items = split(&apps, s.focused);
        for alignment in [Alignment::Left, Alignment::Center] {
            let row = Row { lead: 150.0, reserve: 100.0, ..row(760.0, alignment) };
            let frames = row.frames(&items);
            assert!(frames[0].x >= 150.0 + PADDING);
            assert!(frames.last().unwrap().right() <= 760.0 - PADDING - 100.0 + 0.5);
        }
    }

    #[test]
    fn what_is_at_the_left_end_goes_before_icons_get_narrower() {
        let combined = vec![Item::trash(false); 6];
        let labeled = vec![Item::trash(false); 9];
        let buttons = Buttons { combined, labeled };
        let fits = |max_width, combine| {
            buttons.leave_lead(combine, &Row { lead: 150.0, ..row(max_width, Alignment::Center) })
        };
        assert!(fits(434.0, Combine::Always) && !fits(433.0, Combine::Always));
        assert!(fits(434.0, Combine::WhenFull), "then there are no labels");
        assert!(fits(566.0, Combine::Never) && !fits(565.0, Combine::Never));
    }

    #[test]
    fn text_needs_some_room() {
        assert_eq!(text_room(44.0, 44.0), None);
        assert_eq!(text_room(65.0, 44.0), None);
        assert_eq!(text_room(160.0, 44.0), Some(110.0));
    }

    #[test]
    fn a_pin_whose_buttons_do_not_all_fit_can_still_be_dragged() {
        let (s, apps) = several(&[pin("x"), pin("a")]);
        let items = split(&apps, s.focused);
        let frames = &row(2000.0, Alignment::Left).frames(&items)[..3];
        assert_eq!(drop_index(frames, &items, 2, 5000.0), 2);
        assert_eq!(drop_index(frames, &items, 2, -500.0), 1);
    }

    #[test]
    fn several_buttons_of_one_app_move_together_and_count_once() {
        let (s, apps) = several(&[pin("x"), pin("a"), pin("y")]);
        let items = split(&apps, s.focused);
        let start = ["x", "window 3", "window 5", "window 7", "y", "window 4"];
        assert_eq!(ids(&items), start);
        assert_eq!(app_order(&items), ["x", "a", "y", "b"]);
        let row = row(2000.0, Alignment::Left);
        let drag = |items: &mut Vec<Item>, from: usize, x: f64| {
            let to = drop_index(&row.frames(items), items, from, x);
            if to != from {
                move_app(items, from, to);
            }
            to
        };
        // The middle button of the group, pulled to either end.
        for (x, to, order) in [(-500.0, 1, ["a", "x", "y", "b"]), (5000.0, 4, ["x", "y", "b", "a"])]
        {
            let mut moved = items.clone();
            assert_eq!(drag(&mut moved, 2, x), to);
            assert_eq!(moved[to].id, "window 5");
            assert_eq!(app_order(&moved), order);
        }
        // A single pin jumps over the whole group or not at all.
        let frames = row.frames(&items);
        let middle = frames[2].center().0;
        let mut moved = items.clone();
        assert_eq!(drag(&mut moved, 0, middle - 5.0), 0);
        assert_eq!(drag(&mut moved, 0, middle + 5.0), 3);
        assert_eq!(ids(&moved), ["window 3", "window 5", "window 7", "x", "y", "window 4"]);
        assert_eq!(drag(&mut moved, 3, middle + 5.0), 3, "and it does not flicker back");
        assert_eq!(drag(&mut moved, 3, -500.0), 0);
        assert_eq!(moved, items);
    }

    /// Rows that are centered, against the left edge, and nearly full.
    fn rows() -> Vec<(Vec<Rect>, Magnifier)> {
        let m = Magnifier::new(1.8, 1000.0);
        [
            (9, Alignment::Center),
            (9, Alignment::Left),
            (21, Alignment::Center),
            (30, Alignment::Left),
        ]
        .map(|(n, a)| (button_frames(n, &[], BUTTON_WIDTH, 1000.0, 48.0, a), m))
        .to_vec()
    }

    #[test]
    fn magnified_rows_stay_whole_and_within_the_bar() {
        for (frames, m) in rows() {
            for x in 0..1000 {
                let big = m.apply(&frames, x.into(), 1.0);
                for pair in big.windows(2) {
                    assert!((pair[0].right() - pair[1].x).abs() < 1e-6, "gap at {x}");
                }
                assert!(big.iter().zip(&frames).all(|(b, f)| b.w >= f.w - 1e-6));
                assert!(big[0].x >= m.limits.0 - 1e-6, "{x}: {:?}", big[0]);
                assert!(big[big.len() - 1].right() <= m.limits.1 + 1e-6, "{x}");
            }
        }
    }

    #[test]
    fn every_button_can_be_reached_and_grows_under_the_pointer() {
        for (frames, m) in rows() {
            for i in 0..frames.len() {
                let settled = m.settled(&frames, i).unwrap();
                let again = m.apply(&frames, settled.center().0, 1.0)[i];
                assert!((settled.x - again.x).abs() < 1.0, "{settled:?} {again:?}");
                assert!(settled.w <= frames[i].w * 1.8 + 1e-6);
            }
        }
        let (frames, m) = &rows()[0];
        let big = m.apply(frames, frames[4].center().0, 1.0);
        assert!(big[4].w > frames[4].w * 1.7 && (big[4].center().0 - 500.0).abs() < 1e-6);
        assert!(big[4].w > big[5].w && big[5].w > big[6].w);
    }

    #[test]
    fn magnification_moves_without_jumps_and_rests_at_normal_size() {
        for (frames, m) in rows() {
            let mut last = m.apply(&frames, 0.0, 1.0);
            for x in 1..4000 {
                let next = m.apply(&frames, f64::from(x) / 4.0, 1.0);
                assert!(last.iter().zip(&next).all(|(a, b)| (a.x - b.x).abs() < 2.0), "{x}");
                last = next;
            }
            let near = |a: &[Rect]| a.iter().zip(&frames).all(|(a, b)| (a.x - b.x).abs() < 1e-6);
            assert!(near(&m.apply(&frames, 500.0, 0.0)));
            // Just past either end nothing moves, or the end would flicker.
            for (end, x) in [(0, frames[0].x), (frames.len() - 1, 990.0)] {
                let at = |x| m.apply(&frames, x, 1.0)[end];
                assert_eq!(at(x), at(if end == 0 { x - 9.0 } else { x + 9.0 }));
            }
        }
        assert!(Magnifier::new(1.8, 1000.0).apply(&[], 5.0, 1.0).is_empty());
    }
}
