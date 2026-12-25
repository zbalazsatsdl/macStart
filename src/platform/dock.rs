//! The macOS Dock: reading its pinned apps, and keeping it out of the way.
//!
//! The Dock process also runs Mission Control and the app switcher, so it is
//! never killed for good. It is told to auto-hide with a delay so long that it
//! does not come back when the pointer touches the screen edge.

use std::io;
use std::process::{Command, Stdio};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUserDefaults, ns_string};

use crate::config::DockBackup;

const DOMAIN: &str = "com.apple.dock";
const NEVER: f64 = 86_400.0;

type Dict = NSDictionary<NSString, AnyObject>;

fn preferences() -> Option<Retained<Dict>> {
    NSUserDefaults::standardUserDefaults().persistentDomainForName(&NSString::from_str(DOMAIN))
}

fn child(dict: &Dict, key: &NSString) -> Option<Retained<Dict>> {
    let value = dict.objectForKey(key)?.downcast::<NSDictionary>().ok()?;
    // SAFETY: dictionaries in a property list have string keys.
    Some(unsafe { Retained::cast_unchecked(value) })
}

/// Bundle identifiers of the apps pinned to the Dock, Finder included.
pub fn pinned_apps() -> Vec<String> {
    let mut pins = vec!["com.apple.finder".to_owned()];
    let tiles = preferences()
        .and_then(|p| p.objectForKey(ns_string!("persistent-apps")))
        .and_then(|v| v.downcast::<NSArray>().ok());
    for tile in tiles.iter().flat_map(|t| t.iter()) {
        let Ok(tile) = tile.downcast::<NSDictionary>() else { continue };
        // SAFETY: as in `child`.
        let tile: Retained<Dict> = unsafe { Retained::cast_unchecked(tile) };
        let id = child(&tile, ns_string!("tile-data"))
            .and_then(|d| d.objectForKey(ns_string!("bundle-identifier")))
            .and_then(|v| v.downcast::<NSString>().ok())
            .map(|s| s.to_string());
        if let Some(id) = id.filter(|id| !pins.contains(id)) {
            pins.push(id);
        }
    }
    pins
}

fn current() -> DockBackup {
    let number = |key: &NSString| {
        preferences()?.objectForKey(key)?.downcast::<NSNumber>().ok().map(|n| n.as_f64())
    };
    DockBackup {
        autohide: number(ns_string!("autohide")).map(|v| v != 0.0),
        autohide_delay: number(ns_string!("autohide-delay")),
    }
}

fn run(program: &str, args: &[&str]) -> io::Result<()> {
    let status = Command::new(program).args(args).stdin(Stdio::null()).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{program} {}: {status}", args.join(" "))))
    }
}

/// Hides the Dock and returns the settings to restore later.
pub fn hide() -> io::Result<DockBackup> {
    let backup = current();
    apply(DockBackup { autohide: Some(true), autohide_delay: Some(NEVER) })?;
    Ok(backup)
}

pub fn restore(backup: DockBackup) -> io::Result<()> {
    apply(backup)
}

fn apply(settings: DockBackup) -> io::Result<()> {
    set("autohide", "-bool", settings.autohide.map(|v| v.to_string()))?;
    set("autohide-delay", "-float", settings.autohide_delay.map(|v| v.to_string()))?;
    // launchd starts it again at once, with the new settings.
    run("/usr/bin/killall", &["Dock"])
}

fn set(key: &str, kind: &str, value: Option<String>) -> io::Result<()> {
    const DEFAULTS: &str = "/usr/bin/defaults";
    match value {
        Some(value) => run(DEFAULTS, &["write", DOMAIN, key, kind, &value]),
        // Deleting a key that does not exist fails, and is fine.
        None => run(DEFAULTS, &["delete", DOMAIN, key]).or(Ok(())),
    }
}
