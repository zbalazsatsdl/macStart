//! Heat: icons of apps that keep the processor busy glow.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::app::Controller;
use crate::layout::Item;
use crate::model::Pid;
use crate::platform::cpu::{Meter, Usage};

/// An app glows from this many busy cores, and glows the most at the second.
const RANGE: (f64, f64) = (0.4, 2.5);

#[derive(Default)]
pub struct Heat {
    meter: Meter,
    last: Option<(Instant, HashMap<Pid, Duration>)>,
    /// How many cores each app keeps busy, by its process.
    cores: HashMap<Pid, f64>,
}

impl Heat {
    /// Takes note of how much time everything has used by now. Helpers count for
    /// the app that they work for.
    fn pass(&mut self, now: Instant, usage: &[Usage], apps: &[Pid]) {
        // Too little time says too little.
        if self.last.as_ref().is_some_and(|(t, _)| now - *t < Duration::from_millis(500)) {
            return;
        }
        let times = usage.iter().map(|u| (u.pid, u.time)).collect();
        let Some((then, before)) = self.last.replace((now, times)) else { return };
        let seconds = (now - then).as_secs_f64();
        let known: HashMap<Pid, &Usage> = usage.iter().map(|u| (u.pid, u)).collect();
        let mut busy: HashMap<Pid, f64> = apps.iter().map(|pid| (*pid, 0.0)).collect();
        for u in usage {
            // New ones may have worked for long before anybody looked.
            let Some(earlier) = before.get(&u.pid) else { continue };
            if let Some(app) = owner(u.pid, &known, apps) {
                let time = u.time.saturating_sub(*earlier).as_secs_f64();
                *busy.entry(app).or_default() += time / seconds;
            }
        }
        // Things take a moment to warm up and to cool down.
        const HALF: f64 = 5.0;
        let old = 0.5_f64.powf(seconds / HALF);
        for (pid, cores) in &mut busy {
            *cores = *cores * (1.0 - old) + self.cores.get(pid).unwrap_or(&0.0) * old;
        }
        self.cores = busy;
    }

    pub fn cores(&self, pids: &[Pid]) -> f64 {
        pids.iter().filter_map(|pid| self.cores.get(pid)).sum()
    }

    /// From 0 to 1, in steps, so that icons are not redrawn all the time.
    pub fn of(&self, pids: &[Pid]) -> f64 {
        const STEPS: f64 = 10.0;
        let level = (self.cores(pids) - RANGE.0) / (RANGE.1 - RANGE.0);
        (level.clamp(0.0, 1.0) * STEPS).ceil() / STEPS
    }
}

/// The app that a process belongs to.
fn owner(pid: Pid, known: &HashMap<Pid, &Usage>, apps: &[Pid]) -> Option<Pid> {
    let mut pid = pid;
    for _ in 0..12 {
        if apps.contains(&pid) {
            return Some(pid);
        }
        let usage = known.get(&pid)?;
        pid = usage.responsible.filter(|r| *r != pid).unwrap_or(usage.parent);
    }
    None
}

impl Controller {
    /// Returns whether an icon looks different now.
    pub fn take_temperature(&self) -> bool {
        let snapshot = self.snapshot.borrow().clone();
        let apps: Vec<Pid> = snapshot.apps.iter().map(|a| a.pid).collect();
        let on = |heat: &Heat| -> Vec<f64> { apps.iter().map(|pid| heat.of(&[*pid])).collect() };
        let mut heat = self.heat.borrow_mut();
        let before = on(&heat);
        if self.config.borrow().heat {
            let usage = heat.meter.read();
            heat.pass(Instant::now(), &usage, &apps);
        } else {
            *heat = Heat::default();
        }
        before != on(&heat)
    }

    /// A line for the menu of an app that glows.
    pub fn heat_note(&self, item: &Item) -> Option<String> {
        let heat = self.heat.borrow();
        (heat.of(&item.pids) > 0.0)
            .then(|| format!("Using {:.0}% of a Processor Core", heat.cores(&item.pids) * 100.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(pid: Pid, parent: Pid, responsible: Option<Pid>, seconds: f64) -> Usage {
        Usage { pid, parent, responsible, time: Duration::from_secs_f64(seconds) }
    }

    /// An app with a child of its child, a service that works for it, and
    /// something that has nothing to do with it.
    fn system(work: f64) -> Vec<Usage> {
        vec![
            usage(10, 1, Some(10), 5.0),
            usage(11, 10, Some(11), 1.0),
            usage(12, 11, Some(12), 1.0 + work),
            usage(13, 1, Some(10), 1.0 + work),
            usage(14, 1, Some(14), 1.0 + 99.0 * work),
        ]
    }

    #[test]
    fn helpers_heat_up_their_app() {
        let (mut heat, start) = (Heat::default(), Instant::now());
        heat.pass(start, &system(0.0), &[10, 20]);
        assert_eq!(heat.of(&[10]), 0.0, "one look says nothing");
        for i in 1..12 {
            // Five seconds of work for both in five seconds.
            let now = start + Duration::from_secs(5 * i);
            heat.pass(now, &system(5.0 * i as f64), &[10, 20]);
        }
        assert!((heat.cores(&[10]) - 2.0).abs() < 0.01, "{}", heat.cores(&[10]));
        assert!(heat.of(&[10]) > 0.7 && heat.of(&[20]) == 0.0);
        heat.pass(start + Duration::from_secs(60), &system(55.0), &[10, 20]);
        assert!((heat.cores(&[10]) - 1.0).abs() < 0.01, "it cools down slowly");
    }

    #[test]
    fn a_reused_process_number_is_harmless() {
        let (mut heat, start) = (Heat::default(), Instant::now());
        heat.pass(start, &[usage(10, 1, None, 500.0)], &[10]);
        heat.pass(start + Duration::from_secs(5), &[usage(10, 1, None, 1.0)], &[10]);
        assert_eq!(heat.cores(&[10]), 0.0);
        assert_eq!(owner(5, &HashMap::new(), &[10]), None);
    }
}
