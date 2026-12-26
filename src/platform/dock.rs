//! The macOS Dock: reading its pinned apps and folders, and keeping it out of the way.
//!
//! The Dock process also runs Mission Control and the app switcher, so it is
//! never killed for good. It is told to auto-hide with a delay so long that it
//! does not come back when the pointer touches the screen edge.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSArray, NSDictionary, NSNumber, NSString, NSURL, NSUserDefaults, ns_string,
};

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

/// What the Dock knows about the things in one of its sections.
fn tiles(section: &NSString) -> Vec<Retained<Dict>> {
    let tiles = preferences()
        .and_then(|p| p.objectForKey(section))
        .and_then(|v| v.downcast::<NSArray>().ok());
    let tiles = tiles.iter().flat_map(|t| t.iter()).filter_map(|tile| {
        let tile = tile.downcast::<NSDictionary>().ok()?;
        // SAFETY: as in `child`.
        let tile: Retained<Dict> = unsafe { Retained::cast_unchecked(tile) };
        child(&tile, ns_string!("tile-data"))
    });
    tiles.collect()
}

fn text(dict: &Dict, key: &NSString) -> Option<Retained<NSString>> {
    dict.objectForKey(key)?.downcast::<NSString>().ok()
}

/// Bundle identifiers of the apps pinned to the Dock, Finder included.
pub fn pinned_apps() -> Vec<String> {
    let mut pins = vec!["com.apple.finder".to_owned()];
    for tile in tiles(ns_string!("persistent-apps")) {
        let id = text(&tile, ns_string!("bundle-identifier")).map(|s| s.to_string());
        if let Some(id) = id.filter(|id| !pins.contains(id)) {
            pins.push(id);
        }
    }
    pins
}

/// Paths of the folders in the Dock.
pub fn pinned_folders() -> Vec<String> {
    let path = |tile: Retained<Dict>| {
        let url = text(&*child(&tile, ns_string!("file-data"))?, ns_string!("_CFURLString"))?;
        let url = NSURL::URLWithString(&url).filter(|u| u.isFileURL())?;
        Some(url.path()?.to_string())
    };
    let mut out: Vec<String> = vec![];
    for path in tiles(ns_string!("persistent-others")).into_iter().filter_map(path) {
        if !out.contains(&path) && Path::new(&path).is_dir() {
            out.push(path);
        }
    }
    out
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
