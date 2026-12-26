//! Command-line modes for looking at what MacStart sees without running it.

use std::fs;
use std::path::Path;

use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSApplication, NSBackingStoreType, NSBitmapImageFileType, NSColor, NSView, NSWindow,
    NSWindowStyleMask,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize};

use crate::app;
use crate::config::Config;
use crate::layout::{Item, Kind, furnish, items_for, shows_pins};
use crate::model::{Display, Snapshot};
use crate::platform::dock;
use crate::platform::worker::Worker;
use crate::ui::bar::BarView;
use crate::ui::flyout::FlyoutView;
use crate::{jars, places};

fn look(mtm: MainThreadMarker) -> (Config, Snapshot, Vec<(Display, Vec<Item>)>) {
    let config = Config::load(&Config::path());
    let pins = app::resolve_pins(&config.pins.clone().unwrap_or_else(dock::pinned_apps));
    let mut snapshot = Worker::new().snapshot(app::observe());
    let displays = app::displays(mtm);
    let mut places = places::resolve(&config);
    let mut jars = vec![];
    if config.window_jars {
        snapshot.jarred = jars::put_away(&config.jars, &snapshot);
        jars = jars::items(&config.jars);
    }
    places.splice(0..0, jars.iter().cloned());
    let bars = displays
        .iter()
        .map(|d| {
            let apps = items_for(d, &displays, &snapshot, &pins, config.pins_on);
            let places = if shows_pins(d, config.pins_on) { &places } else { &jars };
            let warn = config.warn_accessibility && !snapshot.ax_trusted;
            (d.clone(), furnish(apps, warn, places))
        })
        .collect();
    (config, snapshot, bars)
}

/// Prints the contents of every bar.
pub fn dump(mtm: MainThreadMarker) {
    let (_, snapshot, bars) = look(mtm);
    println!("accessibility: {}", if snapshot.ax_trusted { "granted" } else { "not granted" });
    for (display, items) in bars {
        let primary = if display.primary { ", primary" } else { "" };
        println!("\n{} (display {}{primary})", display.name, display.id);
        for item in items {
            let state = match &item {
                i if i.kind == Kind::Launcher => "launcher",
                i if i.kind == Kind::Warning => "warning",
                i if i.kind == Kind::Folder => "folder",
                i if matches!(i.kind, Kind::Jar { .. }) => "jar",
                i if i.kind == (Kind::Trash { full: true }) => "full",
                i if i.kind == (Kind::Trash { full: false }) => "empty",
                i if i.minimized => "minimized",
                i if i.active => "active",
                i if i.open => "open",
                _ => "pinned",
            };
            let badge = item.badge.map(|b| format!(" [{b}]")).unwrap_or_default();
            println!("  {state:<9} {}{badge}", item.name);
            for w in item.windows {
                let b = w.bounds;
                println!(
                    "              #{} {}x{} at {},{}{} {}",
                    w.id,
                    b.w,
                    b.h,
                    b.x,
                    b.y,
                    if w.minimized { " minimized" } else { "" },
                    w.title.unwrap_or_default()
                );
            }
        }
    }
}

/// Draws every bar, and the flyout with the most windows, to PNG files.
pub fn render(mtm: MainThreadMarker, dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(dir)?;
    NSApplication::sharedApplication(mtm);
    let (config, _, bars) = look(mtm);
    // SAFETY: constant strings.
    let looks = unsafe { [("light", NSAppearanceNameAqua), ("dark", NSAppearanceNameDarkAqua)] };
    for (look, name) in looks {
        let appearance = NSAppearance::appearanceNamed(name).ok_or("no such appearance")?;
        for (display, items) in &bars {
            let view = BarView::new(mtm, display.id, &config);
            view.set_items(items.clone());
            // The middle of the bar is where the pointer has buttons around it.
            for (kind, pointer) in [("bar", None), ("magnified", Some(display.bounds.w / 2.0))] {
                view.settle(pointer);
                let size = (display.bounds.w, view.wanted_height());
                let file = dir.join(format!("{kind}-{}-{look}.png", view.display()));
                save(mtm, &view, size, &appearance, &file)?;
            }
        }
        if let Some(item) = bars.iter().flat_map(|b| &b.1).max_by_key(|i| i.windows.len()) {
            for (kind, previews) in [("list", false), ("previews", true)] {
                let view = FlyoutView::new(mtm);
                let size = view.set_content(item, previews, 1900.0);
                save(
                    mtm,
                    &view,
                    size,
                    &appearance,
                    &dir.join(format!("flyout-{kind}-{look}.png")),
                )?;
            }
        }
    }
    Ok(())
}

fn save(
    mtm: MainThreadMarker,
    view: &NSView,
    (w, h): (f64, f64),
    appearance: &NSAppearance,
    file: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let frame = NSRect::new(NSPoint::ZERO, NSSize::new(w, h));
    // SAFETY: the window is owned by a `Retained`, so closing must not release.
    let window = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    };
    window.setAppearance(Some(appearance));
    window.setBackgroundColor(Some(&NSColor::windowBackgroundColor()));
    view.setFrame(frame);
    window.setContentView(Some(view));
    // The theme frame draws the window background behind the content.
    let root = unsafe { view.superview() }.ok_or("no frame view")?;
    let image = root.bitmapImageRepForCachingDisplayInRect(frame).ok_or("no bitmap")?;
    root.cacheDisplayInRect_toBitmapImageRep(frame, &image);
    // SAFETY: PNG needs no properties.
    let data = unsafe {
        image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    };
    fs::write(file, data.ok_or("cannot encode")?.to_vec())?;
    println!("{}", file.display());
    Ok(())
}
