//! How many tabs each window has, as far as Accessibility shows them.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use super::ax::{Element, Unresponsive};
use crate::model::WindowId;

/// Tabs can come and go without any announcement, so they are counted again
/// after this long.
const RECOUNT: Duration = Duration::from_secs(4);
/// Finding out that a window has no tabs takes more calls.
const SEARCH: Duration = Duration::from_secs(30);
/// The least time between two looks at a window that is changing.
const BREATHER: Duration = Duration::from_secs(1);

/// Apps whose documents are tabs, but do not say so. In other apps such buttons
/// are more likely the pages of a settings window.
const UNMARKED: [&str; 1] = ["org.nextpadplusplus.mac"];

struct Look {
    at: Instant,
    /// Where the tabs are, so that only the first look has to search.
    bar: Option<Element>,
    count: usize,
}

impl Look {
    /// Whether to look again. `news` is until when there may be something new.
    fn is_due(&self, now: Instant, news: Instant) -> bool {
        let age = now.saturating_duration_since(self.at);
        let usual = if self.count > 0 { RECOUNT } else { SEARCH };
        age >= usual || (self.at < news && age >= BREATHER)
    }
}

#[derive(Default)]
pub struct Tabs(HashMap<WindowId, Look>);

impl Tabs {
    /// The last count, or 0 for a window without tabs.
    pub fn of(&self, window: WindowId) -> usize {
        self.0.get(&window).map_or(0, |l| l.count)
    }

    /// Counts the tabs of a window of the app `key`, if that is due. The last
    /// count stays if the app does not answer.
    pub fn read(
        &mut self,
        window: WindowId,
        element: &Element,
        key: &str,
        news: Instant,
    ) -> Result<(), Unresponsive> {
        let now = Instant::now();
        if self.0.get(&window).is_some_and(|l| !l.is_due(now, news)) {
            return Ok(());
        }
        let look = self.0.entry(window).or_insert(Look { at: now, bar: None, count: 0 });
        look.at = now;
        let unmarked = UNMARKED.contains(&key);
        if let Some(bar) = &look.bar {
            let count = bar.tabs(unmarked)?;
            if count > 0 {
                look.count = count;
                return Ok(());
            }
        }
        // The bar is new, or it was replaced or removed.
        (look.bar, look.count) = match element.tab_bar(unmarked)? {
            Some((bar, count)) => (Some(bar), count),
            None => (None, 0),
        };
        Ok(())
    }

    pub fn retain(&mut self, windows: &HashSet<WindowId>) {
        self.0.retain(|id, _| windows.contains(id));
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_looked_at_more_often_when_they_have_tabs_or_change() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let look = |count| Look { at: at(10_000), bar: None, count };
        let old = at(0);
        assert!(!look(3).is_due(at(13_900), old));
        assert!(look(3).is_due(at(14_000), old));
        assert!(!look(0).is_due(at(14_000), old), "searching takes longer");
        assert!(look(0).is_due(at(40_000), old));
        let news = at(10_500);
        assert!(!look(0).is_due(at(10_600), news), "not all the time while it moves");
        assert!(look(0).is_due(at(11_000), news));
    }
}
