//! MacStart: a Windows 11 style taskbar for macOS, one bar per monitor.

mod app;
mod carry;
mod config;
mod debug;
mod dust;
mod geometry;
mod heat;
mod jars;
mod launches;
mod layout;
mod model;
mod numbers;
mod pairs;
mod penguin;
mod places;
mod platform;
mod rewind;
mod slices;
mod stats;
mod ui;
mod watch;

use std::path::Path;
use std::process::ExitCode;

use objc2::MainThreadMarker;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::NSBundle;

use config::Config;

const USAGE: &str = "\
Usage: macstart [option]

  (no option)      run the taskbar
  --dump           print what each monitor's bar would show, then exit
  --render DIR     draw the bars and the settings to PNG files in DIR, then exit
  --restore-dock   bring back the macOS Dock if MacStart could not do so
  --help           show this text";

fn main() -> ExitCode {
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] if already_running() => Err("MacStart is already running".into()),
        [] => {
            app::run(mtm);
            Ok(())
        }
        ["--dump"] => {
            debug::dump(mtm);
            Ok(())
        }
        ["--render", dir] => debug::render(mtm, Path::new(dir)),
        ["--restore-dock"] => restore_dock(),
        ["--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn already_running() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some_and(|id| {
        NSRunningApplication::runningApplicationsWithBundleIdentifier(&id).len() > 1
    })
}

fn restore_dock() -> Result<(), Box<dyn std::error::Error>> {
    let path = Config::path();
    let mut config = Config::load(&path);
    let Some(backup) = config.dock_backup.take() else {
        return Err("The Dock is not hidden by MacStart".into());
    };
    platform::dock::restore(backup)?;
    config.hide_system_dock = false;
    config.save(&path)?;
    Ok(())
}
