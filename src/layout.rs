//! What each bar shows, where the buttons go, and what a click means.

use crate::config::{Alignment, PinsOn};
use crate::geometry::Rect;
use crate::model::{Display, DisplayId, Pid, Snapshot, Window};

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
/// there, or something else that is always there.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Tells the buttons of one bar apart. An app can have two of them.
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

    /// Pins can be put in another order.
    pub fn movable(&self) -> bool {
        self.pinned && !self.minimized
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

/// Puts the buttons that do not depend on what is running around the others.
pub fn furnish(apps: Vec<Item>, warn: bool, places: &[Item]) -> Vec<Item> {
    let mut out = vec![Item::launcher()];
    if warn {
        out.push(Item::warning());
    }
    out.extend(apps);
    out.extend(places.iter().cloned());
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

/// The buttons that have a separator in front of them: the first minimized one,
/// and the first of the jars, the folders and the Trash.
pub fn splits(items: &[Item]) -> Vec<usize> {
    let section = |item: &Item| match item.kind {
        Kind::Jar { .. } | Kind::Folder | Kind::Trash { .. } => 2,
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

/// Where a pin lands when the button at `from` is dragged so that its center is
/// at `x`. Only pinned buttons can be displaced.
pub fn drop_index(frames: &[Rect], items: &[Item], from: usize, x: f64) -> usize {
    let mut to = from;
    while to > 0 && items[to - 1].movable() && x < frames[to - 1].center().0 {
        to -= 1;
    }
    while to + 1 < frames.len() && items[to + 1].movable() && x > frames[to + 1].center().0 {
        to += 1;
    }
    to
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
        assert!(one[0].movable() && !one[2].movable());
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
    fn dragging_moves_pins_only_among_pins() {
        let d = displays();
        let s = Snapshot {
            apps: vec![app(1, "x")],
            windows: vec![window(1, 1, 0.0)],
            ..Default::default()
        };
        let items = items_for(&d[0], &d, &s, &[pin("a"), pin("b"), pin("c")], PinsOn::AllMonitors);
        let frames = button_frames(4, &[], BUTTON_WIDTH, 1000.0, 48.0, Alignment::Left);
        assert_eq!(drop_index(&frames, &items, 0, frames[2].center().0 + 1.0), 2);
        assert_eq!(drop_index(&frames, &items, 0, 9999.0), 2);
        assert_eq!(drop_index(&frames, &items, 2, 0.0), 0);
        assert_eq!(drop_index(&frames, &items, 1, frames[1].center().0 + 5.0), 1);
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
