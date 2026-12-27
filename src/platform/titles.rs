//! Hearing about new window titles, which the window server does not announce.
//! Every app is asked to say so itself. That is an Accessibility call, so it is
//! made on a thread of its own.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use dispatch2::DispatchQueue;

use super::ax::TitleObserver;
use crate::model::Pid;

/// The apps that are being listened to.
type Heard = Arc<Mutex<HashSet<Pid>>>;

/// Listens until it is dropped.
pub struct Titles {
    wanted: Sender<HashSet<Pid>>,
    heard: Heard,
}

impl Titles {
    /// `changed` is called on the main thread with the process of an app whose
    /// titles may be new.
    pub fn start(changed: fn(Pid)) -> Self {
        let (wanted, rx) = channel();
        let heard = Heard::default();
        let shared = heard.clone();
        thread::Builder::new()
            .name("titles".into())
            .spawn(move || run(&rx, &shared, changed))
            .expect("cannot start a thread");
        Self { wanted, heard }
    }

    /// Chooses the apps to listen to. Those that did not answer before are tried
    /// again.
    pub fn follow(&self, apps: HashSet<Pid>) {
        _ = self.wanted.send(apps);
    }

    /// Whether this app will say when a title changes.
    pub fn hears(&self, pid: Pid) -> bool {
        self.heard.lock().unwrap_or_else(PoisonError::into_inner).contains(&pid)
    }
}

fn run(rx: &Receiver<HashSet<Pid>>, heard: &Heard, changed: fn(Pid)) {
    let mut observers: HashMap<Pid, TitleObserver> = HashMap::new();
    super::hurry(false);
    let heard = || heard.lock().unwrap_or_else(PoisonError::into_inner);
    while let Ok(first) = rx.recv() {
        let wanted = rx.try_iter().last().unwrap_or(first);
        observers.extract_if(|pid, _| !wanted.contains(pid)).for_each(|(_, o)| release(o));
        heard().retain(|pid| wanted.contains(pid));
        for pid in wanted {
            if observers.contains_key(&pid) {
                continue;
            }
            if let Some(observer) = TitleObserver::new(pid, changed) {
                observers.insert(pid, observer);
                heard().insert(pid);
                // A title may have changed before anybody listened.
                DispatchQueue::main().exec_async(move || changed(pid));
            }
        }
    }
    observers.into_values().for_each(release);
}

/// Lets go of an observer where its announcements arrive, so that none is under
/// way meanwhile.
fn release(observer: TitleObserver) {
    DispatchQueue::main().exec_async(move || drop(observer));
}
