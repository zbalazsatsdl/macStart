//! Statistics at the left end of the bar: the memory and swap space in use, how busy the
//! processor is, and the memory of MacStart itself.

use std::time::{Duration, Instant};

use crate::app::{self, Controller};
use crate::config::Config;
use crate::platform::system::{self, Reading, Share, Ticks};

/// Processor use over less time than this jumps around too much to be of use.
const LEAST: Duration = Duration::from_secs(5);

/// One of the statistics as it shows. Equal ones look the same, so that the bar is not
/// drawn again for a difference that nobody can see.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub label: String,
    pub text: String,
    /// How full its meter is, in percent, if it has one.
    pub percent: Option<u8>,
}

/// From top to bottom, and then from left to right.
#[derive(Clone, Debug, PartialEq)]
pub struct Figures {
    pub disk: Vec<Figure>,
    pub memory: Figure,
    pub swap: Figure,
    pub cpu: Figure,
    pub own: Figure,
}

#[derive(Default)]
pub struct Stats {
    disks: Option<(Instant, Vec<Figure>)>,
    last: Option<(Instant, Reading)>,
    /// How busy the processor was between the last two readings, from 0 to 1.
    busy: Option<f64>,
}

impl Stats {
    /// Whether it is time for another reading.
    fn is_due(&self, now: Instant) -> bool {
        self.last.is_none_or(|(then, _)| now - then >= LEAST)
    }

    pub fn pass(&mut self, now: Instant, reading: Reading) {
        let before = self.last.replace((now, reading)).and_then(|(_, last)| last.ticks);
        self.busy = before.zip(reading.ticks).and_then(|(then, now)| busy(then, now));
    }

    pub fn read_disks(&mut self, now: Instant) {
        if self
            .disks
            .as_ref()
            .is_none_or(|(last, _)| now.duration_since(*last) >= Duration::from_secs(60))
        {
            let mut text: Vec<Figure> = system::disks()
                .into_iter()
                .map(|(name, free, total)| Figure {
                    label: name,
                    text: format!("{} free / {}", capacity(free), capacity(total)),
                    percent: Some(percent(1.0 - free as f64 / total as f64)),
                })
                .collect();
            if let Some(seconds) = system::uptime() {
                text.push(Figure { label: "Up".into(), text: uptime(seconds), percent: None });
            }
            self.disks = Some((now, text));
        }
    }

    pub fn figures(&self) -> Figures {
        let reading = self.last.map(|(_, reading)| reading).unwrap_or_default();
        let meter = |label: &str, share: Option<Share>| Figure {
            label: label.to_owned(),
            text: share.map_or_else(unknown, of_total),
            percent: Some(share.map_or(0, |s| percent(s.used as f64 / s.total.max(1) as f64))),
        };
        let busy = self.busy.map(percent);
        Figures {
            disk: self.disks.as_ref().map(|(_, text)| text.clone()).unwrap_or_default(),
            memory: meter("Mem", reading.memory),
            swap: meter("Swp", reading.swap),
            cpu: Figure {
                label: "CPU".into(),
                text: busy.map_or_else(unknown, |busy| format!("{busy}%")),
                percent: Some(busy.unwrap_or(0)),
            },
            own: Figure {
                label: "App".into(),
                text: reading.own.map_or_else(unknown, amount),
                percent: None,
            },
        }
    }
}

fn uptime(seconds: u64) -> String {
    let minutes = seconds / 60;
    let hours = minutes / 60;
    if hours < 24 {
        format!("{hours}h {}m", minutes % 60)
    } else {
        format!("{}d {}h {}m", hours / 24, hours % 24, minutes % 60)
    }
}

fn capacity(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1000.0 {
        format!("{:.2} TB", gb / 1000.0)
    } else if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", gb * 1000.0)
    }
}

fn unknown() -> String {
    "–".to_owned()
}

fn percent(share: f64) -> u8 {
    (share.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// The share of the time that all cores together were busy.
fn busy(then: Ticks, now: Ticks) -> Option<f64> {
    let busy = f64::from(now.busy.wrapping_sub(then.busy));
    let idle = f64::from(now.idle.wrapping_sub(then.idle));
    (busy + idle > 0.0).then_some(busy / (busy + idle))
}

/// As short as in htop: "512M", "1.2G", "24G".
fn amount(bytes: u64) -> String {
    const MEGA: f64 = 1024.0 * 1024.0;
    let mega = (bytes as f64 / MEGA).round();
    if mega < 1000.0 {
        return format!("{mega}M");
    }
    let giga = mega / 1024.0;
    let text = if giga < 99.95 { format!("{giga:.1}") } else { format!("{giga:.0}") };
    format!("{}G", text.strip_suffix(".0").unwrap_or(&text))
}

/// "18.2/24G". The unit shows once if both have the same.
fn of_total(Share { used, total }: Share) -> String {
    if total == 0 {
        return "0".to_owned();
    }
    let (used, total) = (amount(used), amount(total));
    let same = used == "0M" || used.chars().last() == total.chars().last();
    let used = if same { &used[..used.len() - 1] } else { &used };
    format!("{used}/{total}")
}

/// Whether the bar of a monitor has the statistics. They are the same everywhere, so
/// the primary monitor is enough unless the user wants more.
pub fn shows_on(config: &Config, primary: bool) -> bool {
    config.stats && (primary || config.stats_everywhere)
}

impl Controller {
    /// Reads the statistics if they are old enough, and shows them on the bars that
    /// have them. However many those are, there is one reading for all.
    pub fn take_stats(&self) {
        let figures = if self.config.borrow().stats {
            let now = Instant::now();
            let mut stats = self.stats.borrow_mut();
            if stats.is_due(now) {
                stats.pass(now, system::read());
            }
            stats.read_disks(now);
            Some(stats.figures())
        } else {
            self.stats.take();
            None
        };
        // Another monitor may have become the primary one.
        let primary = app::displays(self.mtm).into_iter().find(|d| d.primary).map(|d| d.id);
        for bar in self.bars() {
            let here = shows_on(&self.config.borrow(), Some(bar.display) == primary);
            bar.view.set_figures(figures.as_ref().filter(|_| here));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIGA: u64 = 1 << 30;

    #[test]
    fn uptime_counts_full_days() {
        assert_eq!(uptime(59), "0h 0m");
        assert_eq!(uptime(86400), "1d 0h 0m");
        assert_eq!(uptime(90060), "1d 1h 1m");
    }

    #[test]
    fn amounts_are_short() {
        for (bytes, text) in [
            (0, "0M"),
            (41 << 20, "41M"),
            (999 << 20, "999M"),
            (1000 << 20, "1G"),
            (GIGA * 6 / 5, "1.2G"),
            (24 * GIGA, "24G"),
            (GIGA * 9999 / 100, "100G"),
            (GIGA * 1279 / 10, "128G"),
        ] {
            assert_eq!(amount(bytes), text);
        }
    }

    #[test]
    fn a_unit_that_both_have_shows_once() {
        let text = |used, total| of_total(Share { used, total });
        assert_eq!(text(GIGA * 91 / 5, 24 * GIGA), "18.2/24G");
        assert_eq!(text(336 << 20, 2 * GIGA), "336M/2G");
        assert_eq!(text(0, 2 * GIGA), "0/2G");
        assert_eq!(text(0, 0), "0", "no swap space yet");
    }

    #[test]
    fn processor_use_is_that_since_the_last_reading() {
        let (mut stats, start) = (Stats::default(), Instant::now());
        let at = |busy, idle| Reading { ticks: Some(Ticks { busy, idle }), ..Default::default() };
        stats.pass(start, at(5000, 5000));
        assert_eq!(stats.figures().cpu.text, "–", "one reading says nothing");
        stats.pass(start + LEAST, at(5025, 5075));
        assert_eq!(stats.figures().cpu.text, "25%");
        assert_eq!(stats.figures().cpu.percent, Some(25));
        stats.pass(start + 2 * LEAST, at(5025, 5075));
        assert_eq!(stats.figures().cpu.text, "–", "no time has passed");
    }

    #[test]
    fn counters_that_start_again_are_harmless() {
        let then = Ticks { busy: u32::MAX - 9, idle: u32::MAX - 29 };
        assert_eq!(busy(then, Ticks { busy: 0, idle: 0 }), Some(0.25));
    }

    #[test]
    fn readings_are_not_taken_too_often() {
        let (mut stats, start) = (Stats::default(), Instant::now());
        assert!(stats.is_due(start));
        stats.pass(start, Reading::default());
        assert!(!stats.is_due(start + LEAST / 2) && stats.is_due(start + LEAST));
    }

    #[test]
    fn they_show_on_the_primary_monitor_or_on_all() {
        let on = |stats, stats_everywhere| {
            let config = Config { stats, stats_everywhere, ..Default::default() };
            (shows_on(&config, true), shows_on(&config, false))
        };
        assert_eq!(on(true, false), (true, false));
        assert_eq!(on(true, true), (true, true));
        assert_eq!(on(false, true), (false, false), "they are off");
    }

    #[test]
    fn meters_are_as_full_as_what_they_show() {
        let mut stats = Stats::default();
        assert_eq!(stats.figures().memory.text, "–");
        let memory = Some(Share { used: 6 * GIGA, total: 24 * GIGA });
        let swap = Some(Share::default());
        stats.pass(Instant::now(), Reading { memory, swap, own: Some(41 << 20), ticks: None });
        let figures = stats.figures();
        assert_eq!((figures.memory.percent, figures.swap.percent), (Some(25), Some(0)));
        assert_eq!((figures.own.text.as_str(), figures.own.percent), ("41M", None));
    }
}
