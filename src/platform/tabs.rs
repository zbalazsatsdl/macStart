//! How many tabs each window has, as far as Accessibility shows them.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use super::ax::{Element, TabBar, Unresponsive};
use crate::model::WindowId;

/// Tabs can come and go without any announcement, so those of the app in front
/// are counted again after this long.
const RECOUNT: Duration = Duration::from_secs(8);
/// In other apps they hardly ever change, and finding out that a window has no
/// tabs takes more calls.
const SEARCH: Duration = Duration::from_secs(60);
/// The least time between two looks at a window that is changing.
const BREATHER: Duration = Duration::from_secs(1);

/// Apps whose documents are tabs, but do not say so. In other apps such buttons
/// are more likely the pages of a settings window.
const UNMARKED: [&str; 1] = ["org.nextpadplusplus.mac"];

struct Look {
    at: Instant,
    /// Where the tabs are, so that only the first look has to search.
    bar: Option<TabBar>,
    count: usize,
}

impl Look {
    /// Whether to look again. `news` is until when there may be something new.
    fn is_due(&self, now: Instant, news: Instant, in_front: bool) -> bool {
        let age = now.saturating_duration_since(self.at);
        let usual = if self.count > 0 && in_front { RECOUNT } else { SEARCH };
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
    /// count stays if the app does not answer. Unless it has to be `thorough`, a
    /// bar with as many children as before counts as unchanged.
    pub fn read(
        &mut self,
        window: WindowId,
        element: &Element,
        key: &str,
        news: Instant,
        in_front: bool,
        thorough: bool,
    ) -> Result<(), Unresponsive> {
        let now = Instant::now();
        if self.0.get(&window).is_some_and(|l| !l.is_due(now, news, in_front)) {
            return Ok(());
        }
        let look = self.0.entry(window).or_insert(Look { at: now, bar: None, count: 0 });
        look.at = now;
        let unmarked = UNMARKED.contains(&key);
        if let Some(bar) = &look.bar {
            if !thorough && bar.is_same()? {
                return Ok(());
            }
            let bar = bar.recount(unmarked)?;
            if bar.count > 0 {
                (look.count, look.bar) = (bar.count, Some(bar));
                return Ok(());
            }
        }
        // The bar is new, or it was replaced or removed.
        look.bar = element.tab_bar(unmarked)?;
        look.count = look.bar.as_ref().map_or(0, |bar| bar.count);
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
        assert!(!look(3).is_due(at(17_900), old, true));
        assert!(look(3).is_due(at(18_000), old, true));
        assert!(!look(3).is_due(at(18_000), old, false), "nobody works in that app");
        assert!(!look(0).is_due(at(18_000), old, true), "searching takes longer");
        assert!(look(0).is_due(at(70_000), old, true));
        assert!(look(3).is_due(at(70_000), old, false));
        let news = at(10_500);
        assert!(!look(0).is_due(at(10_600), news, true), "not all the time while it moves");
        assert!(look(0).is_due(at(11_000), news, false));
    }
}
