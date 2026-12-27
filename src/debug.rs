//! Command-line modes for looking at what MacStart sees without running it.

use std::fs;
use std::path::Path;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSApplication, NSBackingStoreType, NSBitmapImageFileType, NSColor, NSView, NSWindow,
    NSWindowStyleMask,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize};

use crate::app;
use crate::config::Config;
use crate::layout::{Buttons, Kind, arrange, display_of, items_for, shows_pins};
use crate::model::{Display, Snapshot, Window};
use crate::platform::dock;
use crate::platform::worker::{Observation, Worker};
use crate::ui::bar::BarView;
use crate::ui::flyout::FlyoutView;
use crate::ui::hint::{self, HintView};
use crate::ui::settings::{SettingsWindow, Status};
use crate::{jars, pairs, places};

fn look(mtm: MainThreadMarker) -> (Config, Snapshot, Vec<(Display, Buttons)>) {
    let config = Config::load(&Config::path());
    let pins = app::resolve_pins(&config.pins.clone().unwrap_or_else(dock::pinned_apps));
    let seen = Observation { count_tabs: config.counts, ..app::observe() };
    let mut snapshot = Worker::new().snapshot(seen);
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
            let mut apps = items_for(d, &displays, &snapshot, &pins, config.pins_on);
            arrange(&mut apps, &config.order);
            let places = if shows_pins(d, config.pins_on) { &places } else { &jars };
            let warn = config.warn_accessibility && !snapshot.ax_trusted;
            let buttons =
                Buttons::new(apps, snapshot.focused, config.combine, warn, places, |item| {
                    let here = |w: &Window| display_of(&w.bounds, &displays) == Some(d.id);
                    pairs::mark(item, &config.pairs, &snapshot, here);
                });
            (d.clone(), buttons)
        })
        .collect();
    (config, snapshot, bars)
}

/// A bar as wide as the monitor, which picks the buttons that fit.
fn bar(
    mtm: MainThreadMarker,
    config: &Config,
    display: &Display,
    buttons: &Buttons,
) -> Retained<BarView> {
    let view = BarView::new(mtm, display.id, config);
    view.setFrameSize(NSSize::new(display.bounds.w, view.wanted_height()));
    view.set_items(buttons.clone());
    view
}

/// Prints the contents of every bar.
pub fn dump(mtm: MainThreadMarker) {
    NSApplication::sharedApplication(mtm);
    let (config, snapshot, bars) = look(mtm);
    println!("accessibility: {}", if snapshot.ax_trusted { "granted" } else { "not granted" });
    for (display, buttons) in bars {
        let items = bar(mtm, &config, &display, &buttons).items();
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
            let badge = item.badge.as_ref().map(|b| format!(" [{b}]")).unwrap_or_default();
            let count = item.count().filter(|_| config.counts);
            let count = count.map(|n| format!(" ({n} open)")).unwrap_or_default();
            let labeled = if item.label.is_some() { " (labeled)" } else { "" };
            let dots: String = item.dots.iter().map(|color| format!(" (dot {color})")).collect();
            println!("  {state:<9} {}{badge}{count}{labeled}{dots}", item.name);
            for w in item.windows {
                let b = w.bounds;
                let pair = item.paired.iter().find(|(id, _)| *id == w.id);
                println!(
                    "              #{} {}x{} at {},{}{}{}{} {}",
                    w.id,
                    b.w,
                    b.h,
                    b.x,
                    b.y,
                    if w.minimized { " minimized" } else { "" },
                    if w.tabs > 0 { format!(" tabs: {}", w.tabs) } else { String::new() },
                    pair.map(|(_, color)| format!(" pair: {color}")).unwrap_or_default(),
                    w.title.unwrap_or_default()
                );
            }
        }
    }
}

/// Draws every bar, also with its number keys, the flyout with the most windows,
/// the suggestion of a pair and the settings window to PNG files.
pub fn render(mtm: MainThreadMarker, dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(dir)?;
    NSApplication::sharedApplication(mtm);
    let (config, _, bars) = look(mtm);
    // SAFETY: constant strings.
    let looks = unsafe { [("light", NSAppearanceNameAqua), ("dark", NSAppearanceNameDarkAqua)] };
    for (look, name) in looks {
        let appearance = NSAppearance::appearanceNamed(name).ok_or("no such appearance")?;
        for (display, buttons) in &bars {
            let view = bar(mtm, &config, display, buttons);
            // The middle of the bar is where the pointer has buttons around it.
            for (kind, pointer) in [("bar", None), ("magnified", Some(display.bounds.w / 2.0))] {
                view.settle(pointer);
                let size = (display.bounds.w, view.wanted_height());
                let file = dir.join(format!("{kind}-{}-{look}.png", view.display()));
                save(mtm, &view, size, &appearance, &file)?;
            }
            view.settle(None);
            view.set_numbers(Some(u16::MAX));
            let size = (display.bounds.w, view.wanted_height());
            let file = dir.join(format!("numbers-{}-{look}.png", view.display()));
            save(mtm, &view, size, &appearance, &file)?;
        }
        if let Some(item) = bars.iter().flat_map(|b| &b.1.combined).max_by_key(|i| i.windows.len())
        {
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
        let view = HintView::new(mtm);
        let row = |path: &str, title: &str| hint::Row {
            path: Some(path.to_owned()),
            title: title.to_owned(),
        };
        view.set_rows([
            row("/System/Applications/TextEdit.app", "Storefront"),
            row("/System/Applications/Preview.app", "A window with a title that is far too long"),
        ]);
        save(mtm, &view, hint::SIZE, &appearance, &dir.join(format!("hint-{look}.png")))?;
        save_settings(mtm, &config, &appearance, dir, look)?;
    }
    Ok(())
}

/// Every page of the settings window. There is no controller in this mode, so
/// nothing in it can change or save anything.
fn save_settings(
    mtm: MainThreadMarker,
    config: &Config,
    appearance: &NSAppearance,
    dir: &Path,
    look: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let settings = SettingsWindow::new(mtm);
    let status =
        Status { starts_at_login: false, may_control_windows: false, may_preview_windows: false };
    settings.show(config, status);
    settings.each_page(|page, window| {
        window.setAppearance(Some(appearance));
        window.layoutIfNeeded();
        let page = page.to_lowercase();
        picture(window, &dir.join(format!("settings-{page}-{look}.png")))
    })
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
    picture(&window, file)
}

/// Draws a window with its frame, which also draws the background.
fn picture(window: &NSWindow, file: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let content = window.contentView().ok_or("no content")?;
    // SAFETY: the window keeps its frame view, and the result is retained.
    let root = unsafe { content.superview() }.ok_or("no frame view")?;
    let bounds = root.bounds();
    let image = root.bitmapImageRepForCachingDisplayInRect(bounds).ok_or("no bitmap")?;
    root.cacheDisplayInRect_toBitmapImageRep(bounds, &image);
    // SAFETY: PNG needs no properties.
    let data = unsafe {
        image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    };
    fs::write(file, data.ok_or("cannot encode")?.to_vec())?;
    println!("{}", file.display());
    Ok(())
}
