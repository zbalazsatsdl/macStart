//! What is open right now, and the rules that decide which of the many
//! surfaces the window server reports are windows a person would recognise.
//!
//! Nothing here calls the OS, so every rule can be tested.

use std::collections::{HashMap, HashSet};

use crate::geometry::Rect;

pub type WindowId = u32;
pub type Pid = i32;
pub type DisplayId = u32;

/// A running application that would appear in the Dock.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub pid: Pid,
    /// Bundle identifier, or the executable path for unbundled programs.
    /// Processes that share a key share one taskbar button.
    pub key: String,
    pub name: String,
    pub path: Option<String>,
    pub hidden: bool,
    /// It has a process, but is not ready yet.
    pub launching: bool,
}

/// A layer-0 surface as reported by the window server.
#[derive(Clone, Debug, PartialEq)]
pub struct RawWindow {
    pub id: WindowId,
    pub pid: Pid,
    pub bounds: Rect,
    pub on_screen: bool,
    pub alpha: f64,
    /// Only available with the Screen Recording permission.
    pub name: Option<String>,
    pub space: SpaceState,
}

impl RawWindow {
    /// Whether this can be a window that was not closed.
    pub fn exists(&self) -> bool {
        plausible(self) && self.space != SpaceState::Nowhere
    }
}

/// Where a surface lives in Mission Control terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpaceState {
    /// Not looked up, or the private Spaces API is unavailable.
    Unknown,
    /// In no Space: closed, or never shown.
    Nowhere,
    /// In a Space some monitor is showing now.
    Visible,
    /// Only in Spaces that no monitor is showing now.
    Elsewhere,
}

/// A window as reported by the Accessibility API.
#[derive(Clone, Debug, PartialEq)]
pub struct AxWindow {
    pub id: WindowId,
    pub title: String,
    pub minimized: bool,
    /// A document window or dialog, as opposed to a palette or popover.
    pub standard: bool,
}

/// A window the taskbar shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub id: WindowId,
    pub pid: Pid,
    pub title: Option<String>,
    pub bounds: Rect,
    pub minimized: bool,
    pub on_screen: bool,
    /// 0 if it has none, or if the app does not tell.
    pub tabs: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub id: DisplayId,
    pub name: String,
    pub primary: bool,
    pub bounds: Rect,
}

/// Everything the bars need to draw themselves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub apps: Vec<App>,
    pub windows: Vec<Window>,
    pub frontmost: Option<Pid>,
    /// The frontmost window of the frontmost app.
    pub focused: Option<WindowId>,
    /// The windows above, those in front first.
    pub front_to_back: Vec<WindowId>,
    /// Unread counts and the like, by application path.
    pub badges: HashMap<String, String>,
    pub ax_trusted: bool,
    /// Windows that are in a jar. The worker does not know about those.
    pub jarred: HashSet<WindowId>,
    /// Everything that could be a window and was not closed. While an app is busy,
    /// some of its windows can be missing above, but not here.
    pub surfaces: HashSet<WindowId>,
}

const MIN_WIDTH: f64 = 100.0;
const MIN_HEIGHT: f64 = 60.0;

/// Picks the real windows out of one app's surfaces.
///
/// `ax` is `None` when Accessibility is not granted or the app did not answer.
/// `confirmed` holds windows that were accepted on screen at some point.
pub fn real_windows(
    app: &App,
    raw: &[RawWindow],
    ax: Option<&[AxWindow]>,
    confirmed: &HashSet<WindowId>,
) -> Vec<Window> {
    // Some toolkits expose no windows to Accessibility at all. An empty answer
    // from an app that plainly has something on screen carries no information.
    let has_visible = raw.iter().any(|w| w.on_screen && plausible(w));
    let ax = ax.filter(|list| !(list.is_empty() && has_visible));
    // Without Accessibility nothing says which windows are minimized. But if an
    // app shows none at all, those it keeps in a visible Space must be.
    let guess = ax.is_none() && !app.hidden && !has_visible;
    let put_away: Vec<&RawWindow> = raw.iter().filter(|w| guess && seems_minimized(w)).collect();

    let mut out: Vec<Window> = Vec::new();
    for w in raw.iter().filter(|w| w.alpha > 0.01) {
        let info = ax.and_then(|list| list.iter().find(|a| a.id == w.id));
        let accepted = match info {
            Some(info) if !info.standard => false,
            Some(info) => w.on_screen || info.minimized || app.hidden,
            None if w.on_screen => ax.is_none() && plausible(w),
            None if w.space == SpaceState::Nowhere => false,
            None if app.hidden => confirmed.contains(&w.id),
            None if guess && seems_minimized(w) => !put_away.iter().any(|o| covers(o, w)),
            // Accessibility only lists windows in visible Spaces, so for the
            // others the window server is the only witness.
            None if w.space == SpaceState::Elsewhere => {
                plausible(w)
                    // Background tabs are separate surfaces with one frame.
                    && !out.iter().any(|o| !o.on_screen && o.bounds == w.bounds)
            }
            None => false,
        };
        if accepted {
            out.push(Window {
                id: w.id,
                pid: w.pid,
                title: info
                    .map(|i| i.title.clone())
                    .or_else(|| w.name.clone())
                    .filter(|t| !t.is_empty()),
                bounds: w.bounds,
                minimized: info.map_or(guess && seems_minimized(w), |i| i.minimized),
                on_screen: w.on_screen,
                tabs: 0,
            });
        }
    }
    out
}

/// Closed windows are in no Space, and those of hidden apps look the same.
fn seems_minimized(w: &RawWindow) -> bool {
    !w.on_screen && w.space == SpaceState::Visible && w.alpha > 0.01 && plausible(w)
}

/// Whether `inner` lies within `outer`, like the popups and background tabs that
/// a window keeps around. Of two with the same frame, the older one counts.
fn covers(outer: &RawWindow, inner: &RawWindow) -> bool {
    let (o, i) = (&outer.bounds, &inner.bounds);
    let within = i.x >= o.x && i.y >= o.y && i.right() <= o.right() && i.bottom() <= o.bottom();
    within && (o != i || outer.id < inner.id)
}

fn plausible(w: &RawWindow) -> bool {
    plausible_size(&w.bounds)
}

/// Whether something this big could be a window. Menu bar strips, find bars and
/// invisible helper surfaces are smaller.
pub fn plausible_size(bounds: &Rect) -> bool {
    bounds.w >= MIN_WIDTH && bounds.h >= MIN_HEIGHT
}

/// The strip of a display that a bar occupies, and the area it was cut from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReservedStrip {
    pub display: Rect,
    pub bar: Rect,
}

/// macOS has no public way to reserve screen space, so zoomed and tiled windows
/// run underneath the bar. Returns the frame such a window should have instead.
///
/// Only windows that reach the bottom of the usable area are touched. A window
/// that was dragged partly off screen, or merely overlaps the bar, stays put.
pub fn frame_clear_of_bar(window: &Rect, strip: &ReservedStrip) -> Option<Rect> {
    let on_this_display = is_over(window, &strip.bar);
    let full_screen = window.y <= strip.display.y && window.h >= strip.display.h;
    let margin = strip.bar.bottom() - window.bottom();
    let snapped = (-1.0..=SNAP).contains(&margin);
    let height = strip.bar.y - margin.max(0.0) - window.y;
    (on_this_display && snapped && !full_screen && height >= MIN_REMAINING)
        .then(|| Rect::new(window.x, window.y, window.w, height))
}

/// Tiled windows can have a margin of about this size.
const SNAP: f64 = 12.0;
const MIN_REMAINING: f64 = 200.0;

fn is_over(window: &Rect, bar: &Rect) -> bool {
    let (cx, _) = window.center();
    cx >= bar.x && cx < bar.right()
}

/// When the bar moved or changed its height, returns the frame for a window that
/// rested on its old top edge, so that it rests on the new one.
pub fn frame_following_bar(
    window: &Rect,
    old: &ReservedStrip,
    new: &ReservedStrip,
) -> Option<Rect> {
    let margin = old.bar.y - window.bottom();
    let height = new.bar.y - margin.max(0.0) - window.y;
    (old.display == new.display
        && old.bar.y != new.bar.y
        && is_over(window, &old.bar)
        && (-1.0..=SNAP).contains(&margin)
        && height >= MIN_REMAINING)
        .then(|| Rect::new(window.x, window.y, window.w, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(hidden: bool) -> App {
        App { pid: 7, key: "a".into(), name: "A".into(), path: None, hidden, launching: false }
    }

    fn raw(id: WindowId, on_screen: bool, space: SpaceState) -> RawWindow {
        RawWindow {
            id,
            pid: 7,
            bounds: Rect::new(id as f64, 0.0, 800.0, 600.0),
            on_screen,
            alpha: 1.0,
            name: None,
            space,
        }
    }

    fn ax(id: WindowId, minimized: bool, standard: bool) -> AxWindow {
        AxWindow { id, title: format!("w{id}"), minimized, standard }
    }

    fn ids(app: &App, raw: &[RawWindow], ax: Option<&[AxWindow]>, seen: &[WindowId]) -> Vec<u32> {
        let seen = seen.iter().copied().collect();
        real_windows(app, raw, ax, &seen).iter().map(|w| w.id).collect()
    }

    use SpaceState::*;

    #[test]
    fn without_accessibility_only_sizeable_visible_windows_count() {
        let mut strip = raw(2, true, Visible);
        strip.bounds.h = 30.0;
        let list = [raw(1, true, Visible), strip, raw(3, false, Nowhere), raw(4, false, Visible)];
        assert_eq!(ids(&app(false), &list, None, &[]), [1]);
    }

    #[test]
    fn accessibility_rejects_palettes_and_unlisted_surfaces() {
        let list = [raw(1, true, Visible), raw(2, true, Visible), raw(3, true, Visible)];
        let info = [ax(1, false, true), ax(2, false, false)];
        assert_eq!(ids(&app(false), &list, Some(&info), &[]), [1]);
    }

    #[test]
    fn minimized_windows_stay_and_keep_their_title() {
        let list = [raw(1, false, Visible)];
        let info = [ax(1, true, true)];
        let got = real_windows(&app(false), &list, Some(&info), &HashSet::new());
        assert!(got[0].minimized);
        assert_eq!(got[0].title.as_deref(), Some("w1"));
    }

    #[test]
    fn without_accessibility_an_app_that_shows_nothing_is_minimized() {
        let mut popup = raw(2, false, Visible);
        popup.bounds = Rect::new(50.0, 50.0, 400.0, 90.0);
        let mut tab = raw(3, false, Visible);
        tab.bounds = raw(1, false, Visible).bounds;
        let mut list = vec![raw(1, false, Visible), popup, tab, raw(4, false, Nowhere)];
        let got = real_windows(&app(false), &list, None, &HashSet::new());
        assert_eq!(got.iter().map(|w| (w.id, w.minimized)).collect::<Vec<_>>(), [(1, true)]);
        assert!(ids(&app(true), &list, None, &[]).is_empty(), "hidden is not minimized");
        assert!(ids(&app(false), &list, Some(&[]), &[]).is_empty(), "it would be listed");
        list.push(raw(5, true, Visible));
        assert_eq!(ids(&app(false), &list, None, &[]), [5]);
    }

    #[test]
    fn empty_accessibility_answer_is_ignored_when_something_is_visible() {
        assert_eq!(ids(&app(false), &[raw(1, true, Visible)], Some(&[]), &[]), [1]);
        assert!(ids(&app(false), &[raw(1, false, Nowhere)], Some(&[]), &[]).is_empty());
    }

    #[test]
    fn hidden_apps_keep_windows_seen_before() {
        let list = [raw(1, false, Visible), raw(2, false, Visible)];
        assert_eq!(ids(&app(true), &list, None, &[2]), [2]);
        assert_eq!(ids(&app(true), &list, Some(&[ax(1, false, true)]), &[]), [1]);
    }

    #[test]
    fn windows_in_other_spaces_count_but_their_background_tabs_do_not() {
        let mut tab = raw(2, false, Elsewhere);
        tab.bounds = raw(1, false, Elsewhere).bounds;
        let list = [raw(1, false, Elsewhere), tab, raw(3, false, Elsewhere)];
        assert_eq!(ids(&app(false), &list, Some(&[]), &[]), [1, 3]);
    }

    fn strip() -> ReservedStrip {
        ReservedStrip {
            display: Rect::new(1920.0, 0.0, 1920.0, 1080.0),
            bar: Rect::new(1920.0, 1032.0, 1920.0, 48.0),
        }
    }

    #[test]
    fn zoomed_window_is_shortened_to_the_bar() {
        let zoomed = Rect::new(1920.0, 30.0, 1920.0, 1050.0);
        assert_eq!(
            frame_clear_of_bar(&zoomed, &strip()),
            Some(Rect::new(1920.0, 30.0, 1920.0, 1002.0))
        );
    }

    #[test]
    fn tiled_window_keeps_its_margin() {
        let tiled = Rect::new(1928.0, 38.0, 900.0, 1034.0);
        let fixed = frame_clear_of_bar(&tiled, &strip()).unwrap();
        assert_eq!(fixed.bottom(), 1024.0);
        assert_eq!(frame_clear_of_bar(&fixed, &strip()), None);
    }

    #[test]
    fn other_windows_are_left_alone() {
        let s = strip();
        for r in [
            Rect::new(1920.0, 0.0, 1920.0, 1080.0),  // full screen
            Rect::new(2000.0, 500.0, 600.0, 700.0),  // dragged off the bottom
            Rect::new(2000.0, 100.0, 600.0, 940.0),  // overlaps the bar a little
            Rect::new(0.0, 30.0, 1920.0, 1050.0),    // other display
            Rect::new(2000.0, 900.0, 600.0, 180.0),  // would become too small
            Rect::new(1920.0, 30.0, 1920.0, 1002.0), // already clear
        ] {
            assert_eq!(frame_clear_of_bar(&r, &s), None, "{r:?}");
        }
    }

    #[test]
    fn windows_on_the_bar_follow_its_edge() {
        let old = strip();
        let mut new = old;
        new.bar = Rect::new(1920.0, 1000.0, 1920.0, 80.0);
        let zoomed = Rect::new(1920.0, 30.0, 1920.0, 1002.0);
        let raised = frame_following_bar(&zoomed, &old, &new).unwrap();
        assert_eq!(raised.bottom(), 1000.0);
        assert_eq!(frame_following_bar(&raised, &new, &old), Some(zoomed));
        assert_eq!(frame_following_bar(&zoomed, &old, &old), None);
        let floating = Rect::new(2000.0, 100.0, 600.0, 500.0);
        assert_eq!(frame_following_bar(&floating, &old, &new), None);
        let elsewhere = Rect::new(0.0, 30.0, 1920.0, 1002.0);
        assert_eq!(frame_following_bar(&elsewhere, &old, &new), None);
    }
}
