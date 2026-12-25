//! Live pieces of windows in the empty part of a bar.

use std::time::{Duration, Instant};

use objc2::AllocAnyThread;
use objc2_app_kit::NSImage;
use objc2_foundation::NSSize;

use crate::app::{Controller, later};
use crate::geometry::Rect;
use crate::model::{DisplayId, Window};
use crate::platform::thumbnails::{self, Image, Shot};
use crate::ui::bar::SliceView;
use crate::ui::icons;
use crate::watch::GONE;

/// A piece of a window that can be resized. It keeps its distance to the edges
/// that it is closer to, so the last line of a log stays the last line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    /// Relative to the window's top left corner.
    rect: Rect,
    /// The size of the window at that time.
    window: (f64, f64),
}

impl Region {
    pub fn new(rect: Rect, window: (f64, f64)) -> Self {
        Self { rect, window }
    }

    /// The piece of a window that now has this size.
    pub fn within(&self, w: f64, h: f64) -> Rect {
        let along = |start: f64, length: f64, old: f64, new: f64| {
            let closer_to_end = start + length / 2.0 > old / 2.0;
            let start = if closer_to_end { start + new - old } else { start };
            let length = length.min(new);
            (start.clamp(0.0, new - length), length)
        };
        let (x, w) = along(self.rect.x, self.rect.w, self.window.0, w);
        let (y, h) = along(self.rect.y, self.rect.h, self.window.1, h);
        Rect::new(x, y, w, h)
    }
}

pub struct Slice {
    id: u64,
    pub window: Window,
    /// Which app it belongs to.
    pub key: String,
    region: Region,
    display: DisplayId,
    /// Stands for what the last picture looked like.
    looks: u64,
    /// When a picture was asked for that has not arrived yet.
    asked: Option<Instant>,
    /// Since when the window has been missing.
    gone: Option<Instant>,
}

/// Wait this long for a picture before asking again.
const LOST: Duration = Duration::from_secs(4);

impl Controller {
    /// Lets the user choose a piece of the window for the bar on `display`.
    pub fn choose_slice(&self, window: Window, display: DisplayId) {
        self.close_flyout();
        if !self.may_look() {
            return;
        }
        // The picture covers the window itself, so it does not matter what lies
        // in front of it.
        let size = (window.bounds.w * 2.0, window.bounds.h * 2.0);
        let shot = Shot::new(window.id, None, size, move |image| {
            let window = window.clone();
            later(Duration::ZERO, move |app| match image {
                Some(image) => {
                    let size = NSSize::new(window.bounds.w, window.bounds.h);
                    let image = NSImage::initWithCGImage_size(NSImage::alloc(), &image.0, size);
                    let frame = app.appkit_rect(&window.bounds);
                    app.choosing.replace(Some((window, display)));
                    app.picker.get().show(image, frame);
                }
                None => app.complain(
                    "This window cannot be captured.",
                    "Some apps protect their windows. Minimized windows and windows in other \
                     Spaces have to be visible first.",
                ),
            });
        });
        thumbnails::capture(vec![shot]);
    }

    /// The user marked a piece, or gave up.
    pub fn slice_chosen(&self, rect: Option<Rect>) {
        // Hiding the picker reports back here once more.
        let chosen = self.choosing.take();
        if let Some(picker) = self.picker.existing() {
            picker.hide();
        }
        let Some((window, display)) = chosen else { return };
        let (Some(rect), Some(app)) = (rect, self.app_of(&window)) else { return };
        let region = Region::new(rect, (window.bounds.w, window.bounds.h));
        self.slices.borrow_mut().push(Slice {
            id: self.next_id(),
            window,
            key: app.key,
            region,
            display,
            looks: 0,
            asked: None,
            gone: None,
        });
        self.keep_pulse();
        self.update_slices();
        self.tend_slices(0);
    }

    pub fn remove_slice(&self, id: u64) {
        self.slices.borrow_mut().retain(|s| s.id != id);
        self.watches.borrow_mut().retain(|w| w.slice.is_none_or(|(slice, _)| slice != id));
        self.update_slices();
        self.update_items();
    }

    /// The window that a slice shows, and which part of it.
    pub fn slice(&self, id: u64) -> Option<(Window, Region)> {
        self.slices.borrow().iter().find(|s| s.id == id).map(|s| (s.window.clone(), s.region))
    }

    /// Tells each bar which slices it has. If a monitor is gone, the primary one
    /// takes over.
    pub fn update_slices(&self) {
        let bars = self.bars();
        let primary = crate::app::displays(self.mtm).first().map(|d| d.id);
        let slices = self.slices.borrow();
        for bar in &bars {
            let mine = slices.iter().filter(|s| {
                let missing = !bars.iter().any(|b| b.display == s.display);
                s.display == bar.display || (missing && primary == Some(bar.display))
            });
            let views = mine.map(|s| {
                let part = s.region.within(s.window.bounds.w, s.window.bounds.h);
                SliceView { id: s.id, size: (part.w, part.h), stale: !s.window.on_screen }
            });
            bar.view.set_slices(views.collect());
        }
    }

    /// Takes the next pictures, and lets go of windows that are gone.
    pub fn tend_slices(&self, beat: u64) {
        if !beat.is_multiple_of(2) || self.slices.borrow().is_empty() {
            return;
        }
        let now = Instant::now();
        let snapshot = self.snapshot.borrow().clone();
        let mut changed = false;
        let mut closed = vec![];
        let mut wanted = vec![];
        for s in self.slices.borrow_mut().iter_mut() {
            let Some(window) = snapshot.windows.iter().find(|w| w.id == s.window.id) else {
                if now - *s.gone.get_or_insert(now) >= GONE {
                    closed.push(s.id);
                }
                continue;
            };
            s.gone = None;
            if s.window != *window {
                s.window = window.clone();
                changed = true;
            }
            if window.on_screen && s.asked.is_none_or(|t| now - t >= LOST) {
                s.asked = Some(now);
                let part = s.region.within(window.bounds.w, window.bounds.h);
                wanted.push((s.id, window.id, part));
            }
        }
        if changed {
            self.update_slices();
        }
        closed.into_iter().for_each(|id| self.remove_slice(id));
        let bars = self.bars();
        let wide = icons::is_wide();
        let shots = wanted.into_iter().filter_map(|(id, window, part)| {
            let pixels = bars.iter().find_map(|b| b.view.slice_pixels(id));
            let Some(pixels) = pixels else {
                // No room for it at the moment.
                self.slice_seen(id, None);
                return None;
            };
            Some(Shot::new(window, Some(part), pixels, move |image| {
                let image = image.and_then(|i| i.compact(wide));
                later(Duration::ZERO, move |app| app.slice_seen(id, image));
            }))
        });
        thumbnails::capture(shots.collect());
    }

    fn slice_seen(&self, id: u64, image: Option<(Image, u64)>) {
        let changed = {
            let mut slices = self.slices.borrow_mut();
            let Some(slice) = slices.iter_mut().find(|s| s.id == id) else { return };
            slice.asked = None;
            image.filter(|(_, looks)| std::mem::replace(&mut slice.looks, *looks) != *looks)
        };
        if let Some((image, _)) = changed {
            for bar in self.bars() {
                bar.view.set_slice_image(id, &image.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_sticks_to_the_closest_edges() {
        let last_line = Region::new(Rect::new(10.0, 580.0, 300.0, 16.0), (800.0, 600.0));
        assert_eq!(last_line.within(800.0, 600.0), Rect::new(10.0, 580.0, 300.0, 16.0));
        assert_eq!(last_line.within(1200.0, 900.0), Rect::new(10.0, 880.0, 300.0, 16.0));
        let clock = Region::new(Rect::new(700.0, 10.0, 90.0, 20.0), (800.0, 600.0));
        assert_eq!(clock.within(1000.0, 300.0), Rect::new(900.0, 10.0, 90.0, 20.0));
    }

    #[test]
    fn a_region_stays_inside_a_small_window() {
        let r = Region::new(Rect::new(300.0, 100.0, 400.0, 300.0), (800.0, 600.0));
        assert_eq!(r.within(350.0, 200.0), Rect::new(0.0, 0.0, 350.0, 200.0));
    }
}
