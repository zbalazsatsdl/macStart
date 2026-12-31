//! The controller: owns the bars, feeds the worker, and carries out clicks.
//!
//! Lives on the main thread for the life of the process. AppKit can call back
//! into it at almost any point (menus run their own event loop), so no
//! `RefCell` borrow is held across a call that shows or closes something.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AllocAnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAlert, NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy,
    NSApplicationDelegate, NSApplicationDidChangeScreenParametersNotification, NSImage,
    NSRunningApplication, NSScreen, NSView, NSWindowDidChangeOcclusionStateNotification,
    NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification,
    NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidHideApplicationNotification,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
    NSWorkspaceDidUnhideApplicationNotification, NSWorkspaceOpenConfiguration,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillLaunchApplicationNotification,
};
use objc2_foundation::{
    NSError, NSFileManager, NSNotification, NSNotificationCenter, NSNotificationName, NSNumber,
    NSObject, NSObjectProtocol, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString,
    NSTimer, NSURL, ns_string,
};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use crate::carry::Trail;
use crate::config::{self, Combine, Config};
use crate::dust::{AWAY, Dust};
use crate::geometry::Rect;
use crate::heat::Heat;
use crate::jars::{self, Awaited};
use crate::launches::Launches;
use crate::layout::{self, Buttons, Click, Item, Kind, Pin, shows_pins};
use crate::model::{App, Display, DisplayId, Pid, ReservedStrip, Snapshot, Window, WindowId};
use crate::numbers::Numbers;
use crate::pairs::{self, Pairing};
use crate::places;
use crate::platform::events::{self, Event};
use crate::platform::thumbnails::{self, Image, Shot};
use crate::platform::titles::Titles;
use crate::platform::worker::{self, Move, Observation, Report, Request, WindowAction};
use crate::platform::{ax, dock, spotlight, window_server};
use crate::rewind::{self, History, Session};
use crate::slices::Slice;
use crate::stats::Stats;
use crate::ui::bar::{Bar, BarView};
use crate::ui::flyout::{Flyout, PREVIEW};
use crate::ui::ghost::Ghost;
use crate::ui::hint::Hint;
use crate::ui::icons;
use crate::ui::lazy::Lazy;
use crate::ui::map::Map;
use crate::ui::menu::{self, Action, Entry};
use crate::ui::picker::Picker;
use crate::ui::settings::{SettingsWindow, Status};
use crate::watch::{Done, Watched};

/// How often to look at everything if the window server does not say when windows
/// change, and how often to take pictures of windows that are new to a watch.
const TICK: f64 = 0.5;
/// How often to look at what nobody announces, such as badges and heat.
const SLOW_TICK: f64 = 10.0;
/// The same while nobody is there, or no bar can be seen.
const RARE_TICK: f64 = 60.0;
/// How often to take pictures of windows.
const PULSE: f64 = 1.0;
/// How soon to look after an announcement. Several often come together.
const SOON: Duration = Duration::from_millis(80);
/// The least time between two looks. The first one after a while does not wait.
const BREATHER: Duration = Duration::from_millis(500);
/// The same while no bar can be seen, as in front of a full-screen window.
const UNSEEN_BREATHER: Duration = Duration::from_secs(2);
/// While windows move, look about twice a second.
const SETTLING: Duration = Duration::from_millis(450);
/// How long to believe that the same apps are running. Changes are announced, and
/// each process has to be asked about separately.
const APPS: Duration = Duration::from_secs(60);
/// The same while an app is starting.
const APPS_STARTING: Duration = Duration::from_secs(1);
/// An app that just started can still change its name or its kind.
const STARTING: Duration = Duration::from_secs(3);
/// Titles are not read again sooner than this.
const TITLES: Duration = Duration::from_secs(3);
/// The least time between two looks because apps announced new titles. Some do
/// that all the time.
const RETITLE: Duration = Duration::from_secs(1);
/// The pointer has to rest on an icon before previews are taken.
const PREVIEW_REST: Duration = Duration::from_millis(120);
/// The system's list of all apps.
const APPS_LIST: &str = "/System/Applications/Apps.app";
const TELL_ME: &str = "Tell Me When It’s Done";
const PIN_PIECE: &str = "Pin a Piece to the Bar…";
const HOVER_OPEN: Duration = Duration::from_millis(400);
const HOVER_CLOSE: Duration = Duration::from_millis(250);

thread_local! {
    static CONTROLLER: OnceCell<&'static Controller> = const { OnceCell::new() };
}

/// `None` before launch has finished, and in the command-line modes.
pub fn controller() -> Option<&'static Controller> {
    CONTROLLER.with(|c| c.get().copied())
}

/// The features in `carry`, `dust`, `numbers`, `pairs`, `rewind`, `slices`, `stats` and
/// `watch` each add their own methods and use the fields named after them.
pub struct Controller {
    pub mtm: MainThreadMarker,
    pub config: RefCell<Config>,
    config_path: PathBuf,
    worker: Sender<Request>,
    pub snapshot: RefCell<Rc<Snapshot>>,
    pins: RefCell<Vec<Pin>>,
    /// The buttons for the folders and the Trash.
    pub places: RefCell<Vec<Item>>,
    bars: RefCell<Vec<Rc<Bar>>>,
    flyout: Lazy<Flyout>,
    /// Exists only while it is open.
    settings: RefCell<Option<Rc<SettingsWindow>>>,
    /// Counts changes that are not saved yet.
    unsaved: Cell<u64>,
    /// Invalidates scheduled flyout changes when the pointer moves on.
    hover: Cell<u64>,
    /// The flyout stays while its own menu is open.
    in_menu: Cell<bool>,
    /// The apps as they were, and until when to believe that.
    running: RefCell<Option<(Instant, Observation)>>,
    front: Cell<Option<Pid>>,
    /// Until when apps are starting.
    starting: Cell<Instant>,
    /// When the next look at the windows is due, if one is planned.
    due: Cell<Option<Instant>>,
    refreshed: Cell<Instant>,
    /// When titles were last looked up because the pointer came to a bar.
    thorough: Cell<Option<Instant>>,
    /// Listens for new titles while they label buttons.
    titles: RefCell<Option<Titles>>,
    /// Apps that announced new titles, which have not been read yet.
    renamed: RefCell<HashSet<Pid>>,
    /// When titles were last read for that.
    retitled: Cell<Instant>,
    /// The monitors are off, or somebody else is using the Mac.
    asleep: Cell<bool>,
    /// No bar could be seen the last time that macOS said something about that.
    unseen: Cell<bool>,
    /// The window server says when windows change.
    announced: Cell<bool>,
    /// Calls `tick`, and how often.
    clock: RefCell<Option<(f64, Retained<NSTimer>)>>,
    /// Runs while something needs pictures of windows, and how often.
    pulse: RefCell<Option<(f64, Retained<NSTimer>)>>,
    beat: Cell<u64>,
    dusted: Cell<Instant>,
    ids: Cell<u64>,

    pub launches: RefCell<Launches>,
    pub heat: RefCell<Heat>,
    /// Windows of jars whose apps are being opened again.
    pub awaited: RefCell<Vec<Awaited>>,
    pub trail: RefCell<Trail>,
    /// Goes up with every throw, and whenever an icon is picked up.
    pub flight: Cell<u64>,
    pub ghost: Lazy<Ghost>,
    pub dust: RefCell<Dust>,
    pub history: RefCell<History>,
    pub rewind: RefCell<Option<Session>>,
    pub map: Lazy<Map>,
    pub slices: RefCell<Vec<Slice>>,
    pub stats: RefCell<Stats>,
    pub picker: Lazy<Picker>,
    /// The window that the picker shows, and the bar that gets the slice.
    pub choosing: RefCell<Option<(Window, DisplayId)>>,
    pub watches: RefCell<Vec<Watched>>,
    pub done: RefCell<Vec<Done>>,
    pub numbers: RefCell<Numbers>,
    pub pairing: RefCell<Pairing>,
    /// Suggests a pair.
    pub hint: Lazy<Hint>,
}

/// What a menu on the bar is about.
pub enum MenuFor<'a> {
    Item(&'a Item),
    Slice(u64),
    /// The empty part.
    Bar,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MacStartDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            Controller::launch(self.mtm());
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            if let Some(app) = controller() {
                app.save_now();
                app.restore_dock();
            }
        }

        /// The app was opened again while it is running.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _app: &NSApplication, _visible: bool) -> bool {
            if let Some(app) = controller() {
                app.open_settings();
            }
            false
        }
    }
);

/// Runs the taskbar until it is told to quit.
pub fn run(mtm: MainThreadMarker) {
    quit_on_signals();
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = Delegate::alloc(mtm).set_ivars(());
    // SAFETY: plain NSObject init.
    let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}

/// Turns SIGTERM and SIGINT into a normal quit, so that the Dock comes back.
fn quit_on_signals() {
    // SAFETY: the set is initialized before use. Blocking the signals before
    // any thread starts leaves `sigwait` as their only receiver.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        std::thread::spawn(move || {
            let mut signal = 0;
            libc::sigwait(&set, &mut signal);
            DispatchQueue::main().exec_async(|| {
                let mtm = MainThreadMarker::new().expect("on the main queue");
                NSApplication::sharedApplication(mtm).terminate(None);
            });
        });
    }
}

/// The monitors, in Quartz coordinates. The first one is the primary.
pub fn displays(mtm: MainThreadMarker) -> Vec<Display> {
    screens(mtm).into_iter().map(|(display, _)| display).collect()
}

fn screens(mtm: MainThreadMarker) -> Vec<(Display, Retained<NSScreen>)> {
    let screens = NSScreen::screens(mtm);
    let Some(height) = screens.firstObject().map(|s| s.frame().size.height) else {
        return vec![];
    };
    screens
        .iter()
        .enumerate()
        .filter_map(|(i, screen)| {
            let number = screen.deviceDescription().objectForKey(ns_string!("NSScreenNumber"))?;
            let display = Display {
                id: number.downcast::<NSNumber>().ok()?.as_u32(),
                name: screen.localizedName().to_string(),
                primary: i == 0,
                bounds: quartz(screen.frame(), height),
            };
            Some((display, screen))
        })
        .collect()
}

/// Converts between AppKit's bottom-left and Quartz' top-left origin.
fn quartz(r: NSRect, primary_height: f64) -> Rect {
    let y = primary_height - r.origin.y - r.size.height;
    Rect::new(r.origin.x, y, r.size.width, r.size.height)
}

/// Along the bottom of the screen, or just above the Dock if that is showing.
fn bar_frame(screen: &NSScreen, height: f64) -> NSRect {
    let (frame, usable) = (screen.frame(), screen.visibleFrame());
    let dock = usable.origin.y - frame.origin.y;
    let y = if dock < 10.0 { frame.origin.y } else { usable.origin.y };
    NSRect::new(NSPoint::new(usable.origin.x, y), NSSize::new(usable.size.width, height))
}

fn frontmost() -> Option<Pid> {
    NSWorkspace::sharedWorkspace().frontmostApplication().map(|a| a.processIdentifier())
}

/// The apps that would be in the Dock, in launch order, and who is in front.
pub fn observe() -> Observation {
    let workspace = NSWorkspace::sharedWorkspace();
    let dock =
        NSRunningApplication::runningApplicationsWithBundleIdentifier(ns_string!("com.apple.dock"));
    let mut seen = Observation {
        frontmost: frontmost(),
        dock: dock.firstObject().map(|dock| dock.processIdentifier()),
        ..Default::default()
    };
    for app in workspace.runningApplications().iter() {
        // Each question goes to another process, and most of these are no apps.
        if !is_app(&app) {
            continue;
        }
        let pid = app.processIdentifier();
        let id = app.bundleIdentifier().map(|s| s.to_string());
        let path = app
            .bundleURL()
            .or_else(|| app.executableURL())
            .and_then(|u| u.path())
            .map(|p| p.to_string());
        seen.apps.push(App {
            pid,
            key: id.or_else(|| path.clone()).unwrap_or_else(|| format!("pid:{pid}")),
            name: app.localizedName().map_or_else(|| format!("{pid}"), |n| n.to_string()),
            path,
            hidden: app.isHidden(),
            launching: !app.isFinishedLaunching(),
        });
    }
    seen
}

/// Whether it would be in the Dock.
fn is_app(app: &NSRunningApplication) -> bool {
    app.activationPolicy() == NSApplicationActivationPolicy::Regular && !app.isTerminated()
}

/// Finds names and paths for pins. Apps that are not installed are left out.
pub fn resolve_pins(keys: &[String]) -> Vec<Pin> {
    let workspace = NSWorkspace::sharedWorkspace();
    let files = NSFileManager::defaultManager();
    keys.iter()
        .filter_map(|key| {
            let path = if key.starts_with('/') {
                NSString::from_str(key)
            } else {
                workspace.URLForApplicationWithBundleIdentifier(&NSString::from_str(key))?.path()?
            };
            files.fileExistsAtPath(&path).then(|| {
                let name = files.displayNameAtPath(&path).to_string();
                Pin {
                    key: key.clone(),
                    name: name.strip_suffix(".app").unwrap_or(&name).to_owned(),
                    path: Some(path.to_string()),
                }
            })
        })
        .collect()
}

pub fn running(pid: Pid) -> Option<Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
}

fn login_service() -> Retained<SMAppService> {
    // SAFETY: no preconditions.
    unsafe { SMAppService::mainAppService() }
}

fn starts_at_login() -> bool {
    // SAFETY: no preconditions.
    unsafe { login_service().status() == SMAppServiceStatus::Enabled }
}

fn status() -> Status {
    Status {
        starts_at_login: starts_at_login(),
        may_control_windows: ax::is_trusted(),
        may_preview_windows: thumbnails::is_allowed(),
    }
}

/// Returns memory that is free but still counted, after something large is gone.
fn give_memory_back() {
    unsafe extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
    }
    // Deferred, since AppKit lets go of windows at the end of the event.
    later(Duration::from_secs(1), |_| {
        // SAFETY: null means all zones, and 0 as much as possible.
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    });
}

/// Calls `f` every so many seconds. The run loop keeps the timer.
pub fn repeat(seconds: f64, f: fn(&Controller)) -> Retained<NSTimer> {
    let block = RcBlock::new(move |_: NonNull<NSTimer>| {
        if let Some(app) = controller() {
            f(app);
        }
    });
    // SAFETY: the block takes the timer. Common modes keep it running while a
    // menu is open.
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(seconds, true, &block);
        timer.setTolerance(seconds / 5.0);
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
        timer
    }
}

/// Keeps a timer that calls `f` every `pace` seconds, or none.
fn keep_time(
    timer: &RefCell<Option<(f64, Retained<NSTimer>)>>,
    pace: Option<f64>,
    f: fn(&Controller),
) {
    let mut timer = timer.borrow_mut();
    if timer.as_ref().map(|(pace, _)| *pace) != pace {
        if let Some((_, old)) = timer.take() {
            old.invalidate();
        }
        *timer = pace.map(|pace| (pace, repeat(pace, f)));
    }
}

/// Runs `f` on the main queue after a delay.
pub fn later(delay: Duration, f: impl FnOnce(&'static Controller) + Send + 'static) {
    let when = DispatchTime::try_from(delay).unwrap_or(DispatchTime::NOW);
    _ = DispatchQueue::main().after(when, move || {
        if let Some(app) = controller() {
            f(app);
        }
    });
}

impl Controller {
    fn launch(mtm: MainThreadMarker) {
        let config_path = Config::path();
        let mut config = Config::load(&config_path);
        let first_run = config.pins.is_none();
        let pins = config.pins.get_or_insert_with(dock::pinned_apps).clone();

        let new_folders = config.folders.is_none();
        config.folders.get_or_insert_with(places::first_folders);
        let places = places::resolve(&config);

        let worker = worker::spawn(|report| {
            DispatchQueue::main().exec_async(move || {
                if let Some(app) = controller() {
                    app.apply(report);
                }
            });
        });
        let app: &'static Controller = Box::leak(Box::new(Controller {
            mtm,
            config: RefCell::new(config),
            config_path,
            worker,
            snapshot: RefCell::default(),
            pins: RefCell::new(resolve_pins(&pins)),
            places: RefCell::new(places),
            bars: RefCell::default(),
            flyout: Lazy::new(mtm),
            settings: RefCell::new(None),
            unsaved: Cell::new(0),
            hover: Cell::new(0),
            in_menu: Cell::new(false),
            running: RefCell::new(None),
            front: Cell::new(None),
            starting: Cell::new(Instant::now()),
            due: Cell::new(None),
            refreshed: Cell::new(Instant::now()),
            thorough: Cell::new(None),
            titles: RefCell::new(None),
            renamed: RefCell::default(),
            retitled: Cell::new(Instant::now()),
            asleep: Cell::new(false),
            unseen: Cell::new(false),
            announced: Cell::new(false),
            clock: RefCell::new(None),
            pulse: RefCell::new(None),
            beat: Cell::new(0),
            dusted: Cell::new(Instant::now()),
            ids: Cell::new(0),
            launches: RefCell::default(),
            heat: RefCell::default(),
            awaited: RefCell::default(),
            trail: RefCell::default(),
            flight: Cell::new(0),
            ghost: Lazy::new(mtm),
            dust: RefCell::default(),
            history: RefCell::default(),
            rewind: RefCell::new(None),
            map: Lazy::new(mtm),
            slices: RefCell::default(),
            stats: RefCell::default(),
            picker: Lazy::new(mtm),
            choosing: RefCell::new(None),
            watches: RefCell::default(),
            done: RefCell::default(),
            numbers: RefCell::default(),
            pairing: RefCell::default(),
            hint: Lazy::new(mtm),
        }));
        CONTROLLER.with(|c| _ = c.set(app));

        if first_run || new_folders {
            app.save();
        }
        if first_run && !ax::is_trusted() {
            ax::request_trust();
        }
        if app.config.borrow().hide_system_dock {
            app.hide_dock();
        }
        app.watch();
        app.tick();
    }

    /// Subscribes to everything macOS does announce. The clock is for the rest.
    fn watch(&'static self) {
        let on = |center: &NSNotificationCenter, name: &NSNotificationName, f: fn(&Controller)| {
            let block = RcBlock::new(move |_: NonNull<NSNotification>| {
                if let Some(app) = controller() {
                    f(app);
                }
            });
            // SAFETY: without a queue the block runs on the posting thread,
            // which is the main thread for all of these. The observer is never
            // removed, like the controller.
            let token = unsafe {
                center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
            };
            std::mem::forget(token);
        };
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: constant strings.
        unsafe {
            for name in [
                NSWorkspaceWillLaunchApplicationNotification,
                NSWorkspaceDidLaunchApplicationNotification,
                NSWorkspaceDidTerminateApplicationNotification,
            ] {
                on(&workspace, name, Controller::apps_changed);
            }
            for name in [
                NSWorkspaceDidHideApplicationNotification,
                NSWorkspaceDidUnhideApplicationNotification,
            ] {
                on(&workspace, name, |app| {
                    app.running.take();
                    app.refresh();
                });
            }
            on(&workspace, NSWorkspaceDidActivateApplicationNotification, Controller::refresh);
            on(&workspace, NSWorkspaceActiveSpaceDidChangeNotification, Controller::refresh);
            for name in [
                NSWorkspaceScreensDidSleepNotification,
                NSWorkspaceSessionDidResignActiveNotification,
            ] {
                on(&workspace, name, |app| app.set_asleep(true));
            }
            for name in [
                NSWorkspaceScreensDidWakeNotification,
                NSWorkspaceSessionDidBecomeActiveNotification,
            ] {
                on(&workspace, name, |app| app.set_asleep(false));
            }
            let center = NSNotificationCenter::defaultCenter();
            on(&center, NSApplicationDidChangeScreenParametersNotification, Controller::tick);
            on(&center, NSWindowDidChangeOcclusionStateNotification, Controller::check_view);
        }

        let announced = events::subscribe(|event| {
            if let Some(app) = controller() {
                app.refresh_within(match event {
                    Event::Moved => SETTLING,
                    Event::Changed => SOON,
                });
            }
        });
        self.announced.set(announced);
        self.set_pace();
    }

    fn set_asleep(&self, asleep: bool) {
        self.asleep.set(asleep);
        if asleep {
            self.set_pace();
        } else {
            self.tick();
        }
        self.keep_pulse();
    }

    /// Notices when the last bar disappears, or the first one comes back.
    fn check_view(&self) {
        let unseen = !self.bars.borrow().iter().any(|bar| bar.is_seen());
        if self.unseen.replace(unseen) == unseen {
            return;
        }
        if unseen {
            self.set_pace();
        } else {
            self.tick();
        }
    }

    /// Runs the clock only as fast as it is of use to somebody.
    fn set_pace(&self) {
        let pace = if self.is_paused() {
            None
        } else if !self.announced.get() {
            Some(TICK)
        } else if self.unseen.get() || window_server::idle_seconds() >= AWAY {
            Some(RARE_TICK)
        } else {
            Some(SLOW_TICK)
        };
        keep_time(&self.clock, pace, Controller::tick);
    }

    /// Nobody can see the bars, and nobody waits to be told that a window is done.
    fn is_paused(&self) -> bool {
        self.asleep.get() && self.watches.borrow().is_empty()
    }

    /// Looks at everything, whether or not something was announced.
    fn tick(&self) {
        // VoiceOver can be turned on at any time, also while nothing else happens.
        self.sync_number_keys();
        if self.is_paused() {
            self.set_pace();
            return;
        }
        self.place_bars();
        self.listen_for_titles();
        self.reread_unheard_titles();
        // If a look is planned, something was announced.
        self.look(false, self.announced.get() && self.due.get().is_none());
        self.remember_windows();
        self.follow_pairs();
        self.settle_dust();
        if !self.unseen.get() {
            self.check_trash();
            self.take_stats();
            if self.take_temperature() {
                self.update_items();
            }
        }
        icons::clear_old();
        let gone = [
            self.flyout.tidy(),
            self.map.tidy(),
            self.picker.tidy(),
            self.ghost.tidy(),
            self.hint.tidy(),
        ];
        if gone.contains(&true) {
            give_memory_back();
        }
    }

    /// Runs the pulse only while there is something to take pictures of, or a mark
    /// to take away.
    pub fn keep_pulse(&self) {
        let needed = !self.watches.borrow().is_empty()
            || !self.slices.borrow().is_empty()
            || !self.done.borrow().is_empty();
        let pace = if self.is_learning() { TICK } else { PULSE };
        keep_time(&self.pulse, (needed && !self.is_paused()).then_some(pace), Controller::beat);
    }

    fn beat(&self) {
        if !self.is_paused() {
            // Only the even ones count, except for windows that are new to a watch.
            let step = if self.is_learning() { 1 } else { 2 - self.beat.get() % 2 };
            let beat = self.beat.get() + step;
            self.beat.set(beat);
            self.tend_watches(beat);
            if !self.unseen.get() {
                self.tend_slices(beat);
            }
        }
        self.keep_pulse();
    }

    fn settle_dust(&self) {
        let now = Instant::now();
        let elapsed = now - self.dusted.replace(now);
        // The clock may jump when the Mac wakes up.
        let elapsed = elapsed.as_secs_f64().min(2.0 * RARE_TICK);
        let there = window_server::idle_seconds() < AWAY;
        let snapshot = self.snapshot.borrow().clone();
        let hours = self.config.borrow().dust_hours;
        let on = |dust: &Dust| -> Vec<f64> {
            snapshot.apps.iter().map(|a| dust.on(&a.key, hours)).collect()
        };
        let before = on(&self.dust.borrow());
        let frontmost = snapshot.frontmost;
        self.dust.borrow_mut().pass(if there { elapsed } else { 0.0 }, &snapshot.apps, frontmost);
        if before != on(&self.dust.borrow()) {
            self.update_items();
        }
    }

    /// A number that was not used before.
    pub fn next_id(&self) -> u64 {
        self.ids.set(self.ids.get() + 1);
        self.ids.get()
    }

    /// Plans a look at the windows, unless one is due before that anyway.
    fn refresh_within(&self, delay: Duration) {
        let now = Instant::now();
        let breather = if self.unseen.get() { UNSEEN_BREATHER } else { BREATHER };
        let due = (now + delay).max(self.refreshed.get() + breather);
        if self.is_paused() || self.due.get().is_some_and(|d| d <= due) {
            return;
        }
        self.due.set(Some(due));
        later(due - now, |app| {
            // Another look may have come first.
            if app.due.get().is_some_and(|d| d <= Instant::now()) {
                app.refresh();
            }
        });
    }

    fn apps_changed(&self) {
        self.running.take();
        self.starting.set(Instant::now() + STARTING);
        self.refresh();
    }

    /// Nobody announces new titles, so they are read again when somebody is about
    /// to see them.
    pub fn update_titles(&self) {
        let now = Instant::now();
        if self.thorough.get().is_none_or(|t| now - t > TITLES) {
            self.thorough.set(Some(now));
            self.look(true, false);
        }
    }

    /// Has apps announce new titles while windows can have labels, and stops
    /// that otherwise. Calling it again retries apps that did not answer.
    fn listen_for_titles(&self) {
        let snapshot = self.snapshot.borrow().clone();
        let wanted = self.config.borrow().combine != Combine::Always && snapshot.ax_trusted;
        let mut titles = self.titles.borrow_mut();
        if !wanted {
            titles.take();
            return;
        }
        let titles = titles.get_or_insert_with(|| {
            Titles::start(|pid| {
                if let Some(app) = controller() {
                    app.renamed(pid);
                }
            })
        });
        titles.follow(snapshot.apps.iter().map(|a| a.pid).collect());
    }

    /// Apps that cannot be listened to are asked with every slow look instead.
    fn reread_unheard_titles(&self) {
        let titles = self.titles.borrow();
        let Some(titles) = titles.as_ref() else { return };
        let snapshot = self.snapshot.borrow().clone();
        let unheard = snapshot.apps.iter().map(|a| a.pid).filter(|pid| !titles.hears(*pid));
        _ = self.worker.send(Request::Retitle(unheard.collect()));
    }

    /// An app announced a new title. Announcements that follow soon are taken
    /// together.
    fn renamed(&self, pid: Pid) {
        let mut renamed = self.renamed.borrow_mut();
        let planned = !renamed.is_empty();
        renamed.insert(pid);
        if planned {
            return;
        }
        let since = self.retitled.get().elapsed();
        later(RETITLE.saturating_sub(since).max(SOON), |app| {
            let pids = app.renamed.take().into_iter().collect();
            app.retitled.set(Instant::now());
            _ = app.worker.send(Request::Retitle(pids));
            if !app.is_paused() {
                app.refresh();
            }
        });
    }

    /// Who is running, as far as that is known without asking for each process.
    fn observation(&self) -> Observation {
        let now = Instant::now();
        let front = frontmost();
        let news = self.front.replace(front) != front;
        let mut running = self.running.borrow_mut();
        let believed = running.take().filter(|(until, seen)| {
            // Something unknown that comes to the front may have become an app.
            let known = !news || seen.apps.iter().any(|a| Some(a.pid) == front);
            now < *until && known
        });
        let (_, seen) = running.insert(believed.unwrap_or_else(|| {
            let starting = now < self.starting.get();
            (now + if starting { APPS_STARTING } else { APPS }, observe())
        }));
        Observation { frontmost: front, ..seen.clone() }
    }

    /// Asks the worker for a new snapshot.
    fn refresh(&self) {
        self.look(false, false);
    }

    /// `quiet` means that nothing was announced since the last look.
    fn look(&self, thorough: bool, quiet: bool) {
        self.due.set(None);
        self.refreshed.set(Instant::now());
        self.set_pace();
        let unseen = self.unseen.get();
        let mut seen = Observation { thorough, quiet, unseen, ..self.observation() };
        let config = self.config.borrow();
        seen.count_tabs = config.counts;
        if config.keep_windows_clear {
            let screens = screens(self.mtm);
            let primary = screens.first().map_or(0.0, |(d, _)| d.bounds.h);
            seen.reserved = screens
                .iter()
                .map(|(display, screen)| ReservedStrip {
                    display: display.bounds,
                    // Leave the same gap above the bar as below it.
                    bar: quartz(bar_frame(screen, config.height + 2.0 * config.gap), primary),
                })
                .collect();
        }
        _ = self.worker.send(Request::Refresh(seen));
    }

    /// Where the windows of a monitor can go: below its menu bar and above ours.
    pub fn usable_area(&self, display: DisplayId) -> Option<Rect> {
        let screens = screens(self.mtm);
        let primary = screens.first()?.0.bounds.h;
        let (_, screen) = screens.into_iter().find(|(d, _)| d.id == display)?;
        let height = {
            let config = self.config.borrow();
            config.height + 2.0 * config.gap
        };
        let bar = quartz(bar_frame(&screen, height), primary);
        let usable = quartz(screen.visibleFrame(), primary);
        Some(Rect { h: bar.y - usable.y, ..usable })
    }

    /// The bar's shelf and the gap below it, in AppKit screen coordinates.
    pub fn bar_rect(&self, display: DisplayId) -> Option<NSRect> {
        let (_, screen) = screens(self.mtm).into_iter().find(|(d, _)| d.id == display)?;
        let config = self.config.borrow();
        Some(bar_frame(&screen, config.height + config.gap))
    }

    /// The monitor at a point in AppKit screen coordinates.
    pub fn display_at(&self, p: NSPoint) -> Option<DisplayId> {
        let inside = |f: NSRect| {
            Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height).contains(p.x, p.y)
        };
        screens(self.mtm).into_iter().find(|(_, s)| inside(s.frame())).map(|(d, _)| d.id)
    }

    /// Converts from Quartz to AppKit screen coordinates.
    pub fn appkit_rect(&self, r: &Rect) -> NSRect {
        let primary = displays(self.mtm).first().map_or(0.0, |d| d.bounds.h);
        NSRect::new(NSPoint::new(r.x, primary - r.bottom()), NSSize::new(r.w, r.h))
    }

    pub fn bars(&self) -> Vec<Rc<Bar>> {
        self.bars.borrow().clone()
    }

    pub fn view(&self, display: DisplayId) -> Option<Retained<BarView>> {
        self.bars.borrow().iter().find(|b| b.display == display).map(|b| b.view.clone())
    }

    /// One bar per monitor, in the right place.
    fn place_bars(&self) {
        let screens = screens(self.mtm);
        let gone: Vec<Rc<Bar>> = {
            let mut bars = self.bars.borrow_mut();
            let (keep, gone) = std::mem::take(&mut *bars)
                .into_iter()
                .partition(|b| screens.iter().any(|(d, _)| d.id == b.display));
            *bars = keep;
            gone
        };
        if !gone.is_empty() {
            self.close_flyout();
        }
        gone.iter().for_each(|b| b.close());

        let mut added = false;
        for (display, screen) in &screens {
            let existing = self.bars().into_iter().find(|b| b.display == display.id);
            let bar = existing.unwrap_or_else(|| {
                added = true;
                let bar = Rc::new(Bar::new(self.mtm, display.id, &self.config.borrow()));
                self.bars.borrow_mut().push(bar.clone());
                bar
            });
            bar.place(bar_frame(screen, self.config.borrow().height));
        }
        if added || !gone.is_empty() {
            self.update_slices();
            self.update_items();
        }
    }

    fn apply(&self, report: Report) {
        let Report { snapshot, settling, strangers } = report;
        if !strangers.is_empty() {
            self.meet(&strangers);
            // Some show a window first and become an app right after that.
            later(rewind::SETTLE, move |app| app.meet(&strangers));
        }
        if let Some(delay) = settling {
            self.refresh_within(delay);
        }
        if **self.snapshot.borrow() == snapshot {
            return;
        }
        let before = self.snapshot.replace(Rc::new(snapshot));
        let snapshot = self.snapshot.borrow().clone();
        let another_app = before.frontmost != snapshot.frontmost;
        self.check_number_press();
        self.follow_launches(&before, &snapshot);
        if another_app {
            self.settle_dust();
        }
        self.follow_pairs();
        self.update_items();
        self.follow_numbers();
        self.follow_switches();
        if before.apps != snapshot.apps || before.ax_trusted != snapshot.ax_trusted {
            self.listen_for_titles();
        }
        // Once now, and once when it has lasted long enough to count.
        self.remember_windows();
        later(rewind::SETTLE + SOON, Controller::remember_windows);
    }

    /// Looks at the apps again if one of these processes is one, but not known yet.
    fn meet(&self, strangers: &[Pid]) {
        let snapshot = self.snapshot.borrow().clone();
        let known = |pid| snapshot.apps.iter().any(|a| a.pid == pid);
        if strangers.iter().any(|p| !known(*p) && running(*p).is_some_and(|app| is_app(&app))) {
            self.running.take();
            self.refresh_within(SOON);
        }
    }

    pub fn update_items(&self) {
        let displays = displays(self.mtm);
        let mut snapshot = self.snapshot.borrow().as_ref().clone();
        let pins = self.pins.borrow().clone();
        let mut places = self.places.borrow().clone();
        let mut jars = vec![];
        let (pins_on, warn, combine) = {
            let config = self.config.borrow();
            if config.window_jars {
                snapshot.jarred = jars::put_away(&config.jars, &snapshot);
                jars = jars::items(&config.jars);
            }
            // Nothing is known before the first look.
            let known = !snapshot.apps.is_empty();
            let warn = config.warn_accessibility && known && !snapshot.ax_trusted;
            (config.pins_on, warn, config.combine)
        };
        // Jars can hold windows of all monitors, so every bar has them.
        places.splice(0..0, jars.iter().cloned());
        for bar in self.bars() {
            let Some(display) = displays.iter().find(|d| d.id == bar.display) else { continue };
            if !bar.view.is_dragging() {
                let mut apps = layout::items_for(display, &displays, &snapshot, &pins, pins_on);
                layout::arrange(&mut apps, &self.config.borrow().order);
                let places = if shows_pins(display, pins_on) { &places } else { &jars };
                let focused = snapshot.focused;
                let buttons = Buttons::new(apps, focused, combine, warn, places, |item| {
                    item.launching =
                        !item.minimized && !item.extra && self.launches.borrow().has(&item.key);
                    if item.running() {
                        self.mark(item, &snapshot);
                        let here = |w: &Window| {
                            layout::display_of(&w.bounds, &displays) == Some(display.id)
                        };
                        pairs::mark(item, &self.config.borrow().pairs, &snapshot, here);
                    }
                });
                bar.view.set_items(buttons);
            }
        }
        if let Some((display, item)) = self.flyout_owner() {
            // Its button may have moved, or lost a window.
            self.show_flyout(display, &item);
        }
    }

    /// Adds what MacStart knows about an app beyond its windows.
    fn mark(&self, item: &mut Item, snapshot: &Snapshot) {
        let calm = item.minimized || item.extra;
        item.heat = if calm { 0.0 } else { self.heat.borrow().of(&item.pids) };
        item.dust = self.dust.borrow().on(&item.key, self.config.borrow().dust_hours);
        let here = |id: WindowId| item.windows.iter().any(|w| w.id == id);
        item.watched = self.watches.borrow().iter().any(|w| here(w.window.id));
        item.done = self.done.borrow().iter().any(|d| {
            let gone = !snapshot.windows.iter().any(|w| w.id == d.window);
            d.key == item.key && ((gone && !item.extra) || here(d.window))
        });
    }

    // Pointer events from the views.

    pub fn hovered(&self, display: DisplayId, item: Option<String>) {
        let id = self.next_hover();
        match item {
            Some(item) if self.flyout_owner().is_some() => self.open_flyout(display, &item),
            Some(item) => later(HOVER_OPEN, move |app| {
                if app.hover.get() == id {
                    app.open_flyout(display, &item);
                }
            }),
            None => self.close_flyout_soon(id),
        }
    }

    pub fn flyout_entered(&self) {
        self.next_hover();
    }

    pub fn flyout_exited(&self) {
        let id = self.next_hover();
        self.close_flyout_soon(id);
    }

    fn next_hover(&self) -> u64 {
        self.hover.set(self.hover.get() + 1);
        self.hover.get()
    }

    fn close_flyout_soon(&self, id: u64) {
        later(HOVER_CLOSE, move |app| {
            if app.hover.get() == id && !app.in_menu.get() {
                app.hide_flyout();
            }
        });
    }

    pub fn close_flyout(&self) {
        self.next_hover();
        self.hide_flyout();
    }

    fn hide_flyout(&self) {
        if let Some(flyout) = self.flyout.existing() {
            flyout.close();
        }
    }

    /// The bar and the id of the item that the flyout belongs to, while it is open.
    fn flyout_owner(&self) -> Option<(DisplayId, String)> {
        self.flyout.existing()?.owner()
    }

    pub fn has_flyout(&self) -> bool {
        self.flyout_owner().is_some()
    }

    /// Shows the flyout and asks for new previews.
    fn open_flyout(&self, display: DisplayId, item: &str) {
        self.close_hint();
        self.update_titles();
        self.show_flyout(display, item);
        if !thumbnails::is_allowed() {
            return;
        }
        let (id, item) = (self.hover.get(), item.to_owned());
        later(PREVIEW_REST, move |app| {
            if app.hover.get() == id {
                app.take_previews(display, &item);
            }
        });
    }

    fn take_previews(&self, display: DisplayId, id: &str) {
        let Some(view) = self.view(display) else { return };
        let Some((item, _)) = view.button(id) else { return };
        let scale = view.window().map_or(2.0, |w| w.backingScaleFactor());
        let size = (PREVIEW.0 * scale, PREVIEW.1 * scale);
        let wide = icons::is_wide();
        let shot = |id| {
            Shot::new(id, None, size, move |image| {
                let Some((image, _)) = image.and_then(|i| i.compact(wide)) else { return };
                later(Duration::ZERO, move |app| app.show_preview(id, &image));
            })
        };
        thumbnails::capture(item.windows.iter().map(|w| shot(w.id)).collect());
    }

    /// A button, and where it and its screen are, in AppKit screen coordinates.
    pub fn button_place(&self, display: DisplayId, id: &str) -> Option<(Item, NSRect, NSRect)> {
        let (_, screen) = screens(self.mtm).into_iter().find(|(d, _)| d.id == display)?;
        let (item, frame) = self.view(display)?.button(id)?;
        let bar = bar_frame(&screen, self.config.borrow().height);
        let button = NSRect::new(
            NSPoint::new(bar.origin.x + frame.x, bar.origin.y),
            NSSize::new(frame.w, frame.h),
        );
        Some((item, button, screen.frame()))
    }

    fn show_flyout(&self, display: DisplayId, id: &str) {
        let Some((item, button, screen)) = self.button_place(display, id) else {
            self.hide_flyout();
            return;
        };
        self.flyout.get().show(display, &item, button, screen, thumbnails::is_allowed());
    }

    fn show_preview(&self, id: WindowId, image: &Image) {
        let image = NSImage::initWithCGImage_size(NSImage::alloc(), &image.0, NSSize::ZERO);
        if let Some(flyout) = self.flyout.existing() {
            flyout.set_image(id, image);
        }
    }

    pub fn clicked(&self, display: DisplayId, item: &Item) {
        if item.kind != Kind::App {
            self.close_flyout();
        }
        match item.kind {
            Kind::App => self.app_clicked(display, item),
            Kind::Launcher if ax::is_trusted() => spotlight::toggle(),
            // Keys cannot be pressed without the permission.
            Kind::Launcher => self.open_file(APPS_LIST),
            Kind::Warning => self.allow_accessibility(),
            Kind::Jar { id, .. } => self.toggle_jar(id),
            Kind::Folder => self.list_folder(display, item),
            Kind::Trash { .. } => self.open_trash(),
        }
    }

    /// Opens the list of apps that have the permission. The system's own dialog
    /// also puts MacStart on it.
    pub fn allow_accessibility(&self) {
        ax::request_trust();
        let page = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
        if let Some(url) = NSURL::URLWithString(&NSString::from_str(page)) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }

    fn app_clicked(&self, display: DisplayId, item: &Item) {
        self.acknowledge(item);
        self.forget_number_press();
        let snapshot = self.snapshot.borrow().clone();
        let partner = self.partner(display, item, snapshot.focused);
        let click = partner.map_or_else(|| layout::click(item, &snapshot), Click::Raise);
        self.carry_out(display, item, click);
    }

    /// Does what a click or a number key on an app's button means.
    pub fn carry_out(&self, display: DisplayId, item: &Item, click: Click) {
        match click {
            Click::Open => {
                self.close_flyout();
                self.open(&item.key, item.path.as_deref());
            }
            Click::Raise(w) => {
                self.close_flyout();
                self.raise(&w);
            }
            Click::Minimize(w) => {
                self.close_flyout();
                self.minimize(&w);
            }
            Click::ChooseWindow => {
                self.next_hover();
                self.open_flyout(display, &item.id);
            }
        }
    }

    /// A window was chosen in the flyout.
    pub fn picked(&self, window: &Window, close: bool) {
        if close {
            self.act(window, WindowAction::Close);
        } else {
            self.close_flyout();
            self.raise(window);
        }
    }

    pub fn slice_clicked(&self, id: u64) {
        if let Some((window, _)) = self.slice(id) {
            self.raise(&window);
        }
    }

    pub fn show_desktop(&self) {
        window_server::toggle_show_desktop();
    }

    pub fn show_menu(&self, view: &BarView, about: MenuFor, x: f64, y: f64) {
        self.close_flyout();
        let entries = match about {
            MenuFor::Item(item) => match item.kind {
                Kind::App => self.item_menu(item, view.display()),
                Kind::Launcher => self.bar_menu(view.display()),
                _ => self.special_menu(item),
            },
            MenuFor::Slice(id) => self.slice_menu(id),
            MenuFor::Bar => self.bar_menu(view.display()),
        };
        menu::show(entries, view, x, y);
    }

    /// The menu of one window in the flyout.
    pub fn show_window_menu(&self, view: &NSView, window: &Window, at: NSPoint) {
        let Some((display, _)) = self.flyout_owner() else { return };
        let mut entries = self.window_entries(std::slice::from_ref(window), display);
        entries.push(Entry::Separator);
        entries.push(Entry::new("Close Window", Action::CloseWindows(vec![window.clone()])));
        self.in_menu.set(true);
        menu::show(entries, view, at.x, at.y);
        self.in_menu.set(false);
        self.close_flyout();
    }

    fn bar_menu(&self, display: DisplayId) -> Vec<Entry> {
        let mut out = vec![];
        let others = self.others(display);
        for other in &others {
            let title = match others.len() {
                1 => "Swap Windows Between Monitors".to_owned(),
                _ => format!("Swap Windows With “{}”", other.name),
            };
            out.push(Entry::new(title, Action::Swap(display, other.id)));
        }
        out.push(match self.unused_apps().len() {
            0 => Entry::Note("No Unused Apps to Quit".to_owned()),
            1 => Entry::new("Quit 1 Unused App…", Action::Sweep),
            n => Entry::new(format!("Quit {n} Unused Apps…"), Action::Sweep),
        });
        out.push(Entry::Separator);
        if self.config.borrow().window_jars {
            out.push(Entry::new("Put Windows in a Jar…", Action::NewJar(display, vec![])));
            out.push(Entry::Separator);
        }
        let trash = self.config.borrow().trash;
        out.push(Entry::new("Add Folder…", Action::AddFolder));
        out.push(Entry::checked("Show Trash", Action::ShowTrash(!trash), trash));
        out.push(Entry::Separator);
        out.push(Entry::new("MacStart Settings…", Action::Settings));
        out.push(Entry::Separator);
        out.push(Entry::new("Quit MacStart", Action::QuitMacStart));
        out
    }

    /// The menu of a button that is not an app.
    fn special_menu(&self, item: &Item) -> Vec<Entry> {
        let path = item.path.clone().unwrap_or_default();
        let mut out = match item.kind {
            Kind::App | Kind::Launcher => vec![],
            Kind::Jar { id, .. } => self.jar_menu(id),
            Kind::Warning => vec![
                Entry::new("Allow Accessibility…", Action::AllowAccessibility),
                Entry::new("Hide This Warning", Action::HideWarning),
            ],
            Kind::Folder => vec![
                Entry::new("Open in Finder", Action::OpenFile(path.clone())),
                Entry::new("Add Another Folder…", Action::AddFolder),
                Entry::new("Remove from Bar", Action::RemoveFolder(path)),
            ],
            Kind::Trash { full } => vec![
                Entry::new("Open Trash", Action::OpenTrash),
                if full {
                    Entry::new("Empty Trash…", Action::EmptyTrash)
                } else {
                    Entry::Note("Trash Is Empty".to_owned())
                },
                Entry::new("Remove from Bar", Action::ShowTrash(false)),
            ],
        };
        out.push(Entry::Separator);
        out.push(Entry::new("MacStart Settings…", Action::Settings));
        out
    }

    fn slice_menu(&self, id: u64) -> Vec<Entry> {
        let Some((window, _)) = self.slice(id) else { return vec![] };
        let watched = self.is_watching(window.id, Some(id));
        vec![
            Entry::checked(TELL_ME, Action::Watch(window.clone(), Some(id)), watched),
            Entry::new("Show Window", Action::Raise(window)),
            Entry::Separator,
            Entry::new("Remove from Bar", Action::RemoveSlice(id)),
        ]
    }

    /// What can be done with windows of one app, besides opening and closing.
    fn window_entries(&self, windows: &[Window], display: DisplayId) -> Vec<Entry> {
        let title = |w: &Window| shorten(w.title.as_deref().unwrap_or("Untitled"), 50);
        let watch = |title: String, w: &Window| {
            Entry::checked(title, Action::Watch(w.clone(), None), self.is_watching(w.id, None))
        };
        let slice =
            |title: String, w: &Window| Entry::new(title, Action::ChooseSlice(w.clone(), display));
        // Other windows cannot be captured.
        let visible: Vec<&Window> = windows.iter().filter(|w| w.on_screen).collect();
        let mut out = match visible.as_slice() {
            [] => vec![],
            [w] => vec![watch(TELL_ME.to_owned(), w), slice(PIN_PIECE.to_owned(), w)],
            _ => vec![
                Entry::Submenu(
                    TELL_ME.to_owned(),
                    visible.iter().map(|w| watch(title(w), w)).collect(),
                ),
                Entry::Submenu(
                    PIN_PIECE.to_owned(),
                    visible.iter().map(|w| slice(title(w), w)).collect(),
                ),
            ],
        };
        out.extend(self.pair_entries(windows));
        let others = self.others(display);
        for other in &others {
            let title = match others.len() {
                1 => "Move to Other Monitor".to_owned(),
                _ => format!("Move to “{}”", other.name),
            };
            let windows = windows.to_vec();
            out.push(Entry::new(title, Action::Move { windows, from: display, to: other.id }));
        }
        out
    }

    fn item_menu(&self, item: &Item, display: DisplayId) -> Vec<Entry> {
        let mut out = vec![];
        for w in &item.windows {
            let title = w.title.as_deref().unwrap_or(&item.name);
            out.push(Entry::new(shorten(title, 50), Action::Raise(w.clone())));
        }
        if !out.is_empty() {
            out.push(Entry::Separator);
            out.extend(self.window_entries(&item.windows, display));
            out.extend(self.jar_entry(&item.windows, display));
            out.push(Entry::Separator);
        }
        out.push(Entry::new(
            item.name.clone(),
            Action::Open { key: item.key.clone(), path: item.path.clone() },
        ));
        if item.pinned {
            out.push(Entry::new("Unpin from Taskbar", Action::Unpin(item.key.clone())));
        } else if !item.key.starts_with("pid:") {
            out.push(Entry::new("Pin to Taskbar", Action::Pin(item.key.clone())));
        }
        if let Some(path) = &item.path {
            out.push(Entry::new("Show in Finder", Action::ShowInFinder(path.clone())));
        }
        if item.running() {
            out.push(Entry::Separator);
            out.extend(self.heat_note(item).map(Entry::Note));
            out.push(Entry::new("Hide", Action::Hide(item.pids.clone())));
            if !item.windows.is_empty() && self.snapshot.borrow().ax_trusted {
                let title =
                    if item.windows.len() == 1 { "Close Window" } else { "Close All Windows" };
                out.push(Entry::new(title, Action::CloseWindows(item.windows.clone())));
            }
            out.push(Entry::new("Quit", Action::Quit(item.pids.clone())));
        }
        out.push(Entry::Separator);
        out.push(Entry::new("MacStart Settings…", Action::Settings));
        out
    }

    pub fn perform(&self, action: Action) {
        match action {
            Action::Open { key, path } => self.open(&key, path.as_deref()),
            Action::Raise(w) => self.raise(&w),
            Action::CloseWindows(windows) => {
                windows.iter().for_each(|w| self.act(w, WindowAction::Close));
            }
            Action::Pin(key) => self.set_pinned(&key, true),
            Action::Unpin(key) => self.set_pinned(&key, false),
            Action::ShowInFinder(path) => {
                let root = ns_string!("");
                NSWorkspace::sharedWorkspace()
                    .selectFile_inFileViewerRootedAtPath(Some(&NSString::from_str(&path)), root);
            }
            Action::OpenFile(path) => self.open_file(&path),
            Action::NewJar(display, windows) => self.new_jar(display, &windows),
            Action::FillJar(id, windows) => self.fill_jar(id, &windows),
            Action::ToggleJar(id) => self.toggle_jar(id),
            Action::TakeOut(id, window) => self.take_out(id, window),
            Action::RenameJar(id) => self.rename_jar(id),
            Action::BreakJar(id) => self.break_jar(id),
            Action::AddFolder => self.add_folder(),
            Action::RemoveFolder(path) => self.edit_folders(|f| f.retain(|p| *p != path)),
            Action::ShowTrash(show) => self.show_trash(show),
            Action::OpenTrash => self.open_trash(),
            Action::EmptyTrash => self.empty_trash(),
            Action::AllowAccessibility => self.allow_accessibility(),
            Action::HideWarning => {
                self.config.borrow_mut().warn_accessibility = false;
                self.save();
                self.update_items();
            }
            Action::Hide(pids) => {
                pids.into_iter().filter_map(running).for_each(|a| _ = a.hide());
            }
            Action::Quit(pids) => {
                pids.into_iter().filter_map(running).for_each(|a| _ = a.terminate());
            }
            Action::Watch(window, None) => self.toggle_watch(window, None),
            Action::Watch(_, Some(id)) => {
                if let Some((window, region)) = self.slice(id) {
                    self.toggle_watch(window, Some((id, region)));
                }
            }
            Action::ChooseSlice(window, display) => self.choose_slice(window, display),
            Action::RemoveSlice(id) => self.remove_slice(id),
            Action::Pair(current, other) => self.toggle_pair(&current, &other),
            Action::Unpair(id) => self.unpair(id),
            Action::Move { windows, from, to } => self.move_windows(&windows, from, to),
            Action::Swap(a, b) => self.swap_windows(a, b),
            Action::Sweep => self.sweep(),
            Action::Settings => self.open_settings(),
            Action::QuitMacStart => NSApplication::sharedApplication(self.mtm).terminate(None),
        }
    }

    // Acting on other apps.

    /// Launches the app, or does what clicking it in the Dock does if it is
    /// already running: bring it forward and have it open a window if needed.
    pub fn open(&self, key: &str, path: Option<&str>) {
        if let Some(path) = path.filter(|p| p.ends_with(".app")) {
            let config = NSWorkspaceOpenConfiguration::configuration();
            config.setActivates(true);
            let url = NSURL::fileURLWithPath(&NSString::from_str(path));
            if !self.snapshot.borrow().apps.iter().any(|a| a.key == key) {
                self.launching(key);
            }
            let key = key.to_owned();
            let opened = RcBlock::new(move |_: *mut NSRunningApplication, e: *mut NSError| {
                if !e.is_null() {
                    let key = key.clone();
                    later(Duration::ZERO, move |app| app.launch_failed(&key));
                }
            });
            NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
                &url,
                &config,
                Some(&opened),
            );
            return;
        }
        // An unbundled program can only be brought forward.
        let snapshot = self.snapshot.borrow().clone();
        for app in snapshot.apps.iter().filter(|a| a.key == key) {
            if let Some(app) = running(app.pid) {
                app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
            }
        }
    }

    pub fn app_of(&self, window: &Window) -> Option<App> {
        self.snapshot.borrow().apps.iter().find(|a| a.pid == window.pid).cloned()
    }

    fn raise(&self, window: &Window) {
        if self.snapshot.borrow().ax_trusted {
            if let Some(app) = running(window.pid).filter(|a| a.isHidden()) {
                app.unhide();
            }
            self.act(window, WindowAction::Raise);
        } else if let Some(app) = self.app_of(window) {
            // Without Accessibility only whole apps can be brought forward.
            self.open(&app.key, app.path.as_deref());
        }
    }

    fn minimize(&self, window: &Window) {
        if self.snapshot.borrow().ax_trusted {
            self.act(window, WindowAction::Minimize);
        } else if let Some(app) = running(window.pid) {
            // The closest thing that needs no permission.
            app.hide();
        }
    }

    pub fn act(&self, window: &Window, action: WindowAction) {
        _ = self.worker.send(Request::Act { pid: window.pid, window: window.id, action });
        self.refresh();
    }

    pub fn send_moves(&self, moves: Vec<Move>) {
        _ = self.worker.send(Request::Arrange(moves));
        self.refresh();
    }

    // Settings.

    pub fn save(&self) {
        if let Err(e) = self.config.borrow().save(&self.config_path) {
            eprintln!("macstart: cannot save {}: {e}", self.config_path.display());
        }
    }

    /// Dragging a slider makes many changes, so the file waits for a pause.
    fn save_soon(&self) {
        let id = self.unsaved.get() + 1;
        self.unsaved.set(id);
        later(Duration::from_millis(500), move |app| {
            if app.unsaved.get() == id {
                app.save_now();
            }
        });
    }

    /// For changes that happen all the time and are no great loss.
    pub fn save_at_quit(&self) {
        // A higher number would put off a save that is already planned.
        if self.unsaved.get() == 0 {
            self.unsaved.set(1);
        }
    }

    fn save_now(&self) {
        if self.unsaved.take() > 0 {
            self.save();
        }
    }

    pub fn open_settings(&self) {
        self.close_flyout();
        let window = {
            let mut settings = self.settings.borrow_mut();
            if settings.is_none() {
                self.follow_settings();
            }
            settings.get_or_insert_with(|| Rc::new(SettingsWindow::new(self.mtm))).clone()
        };
        self.update_settings();
        window.open();
    }

    /// Permissions are granted outside of the app, so look at them while the
    /// settings are open. Afterwards the window goes away.
    fn follow_settings(&self) {
        later(Duration::from_secs(1), |app| {
            let Some(window) = app.settings.borrow().clone() else { return };
            if window.is_open() {
                if window.status() != Some(status()) {
                    app.update_settings();
                }
                app.follow_settings();
            } else {
                app.settings.take();
                drop(window);
                give_memory_back();
            }
        });
    }

    /// Brings an open settings window up to date.
    fn update_settings(&self) {
        let window = self.settings.borrow().clone();
        if let Some(window) = window {
            window.show(&self.config.borrow(), status());
        }
    }

    /// Applies a change from the settings window.
    pub fn change_settings(&self, change: impl FnOnce(&mut Config)) {
        let dock_was_hidden = self.config.borrow().hide_system_dock;
        {
            let mut config = self.config.borrow_mut();
            change(&mut config);
            config.sanitize();
        }
        for bar in self.bars() {
            bar.view.configure(&self.config.borrow());
        }
        self.place_bars();
        self.sync_number_keys();
        self.take_stats();
        self.take_temperature();
        self.update_items();
        self.listen_for_titles();
        self.save_soon();
        let hide_dock = self.config.borrow().hide_system_dock;
        if hide_dock != dock_was_hidden {
            if hide_dock { self.hide_dock() } else { self.restore_dock() }
        }
        self.update_settings();
    }

    pub fn set_pinned(&self, key: &str, pinned: bool) {
        self.edit_pins(|pins| config::set_pinned(pins, key, pinned));
    }

    fn edit_pins(&self, change: impl FnOnce(&mut Vec<String>)) {
        let mut keys = self.config.borrow().pins.clone().unwrap_or_default();
        change(&mut keys);
        self.pins.replace(resolve_pins(&keys));
        self.config.borrow_mut().pins = Some(keys);
        self.save();
        self.update_items();
        self.update_settings();
    }

    /// An app was moved on a bar, which now has its apps in the order `shown`.
    pub fn reorder_apps(&self, shown: &[String], moved: &str) {
        let snapshot = self.snapshot.borrow().clone();
        let order = {
            let config = self.config.borrow();
            let mut all: Vec<String> = vec![];
            let pins = config.pins.iter().flatten();
            for key in config.order.iter().chain(pins).chain(snapshot.apps.iter().map(|a| &a.key)) {
                // Some keys only have a meaning while the app runs.
                let gone = key.starts_with("pid:") && !snapshot.apps.iter().any(|a| a.key == *key);
                if !gone && !all.contains(key) {
                    all.push(key.clone());
                }
            }
            layout::reordered(&all, shown, moved)
        };
        self.config.borrow_mut().order.clone_from(&order);
        self.edit_pins(|pins| pins.sort_by_key(|pin| order.iter().position(|k| k == pin)));
    }

    fn hide_dock(&self) {
        // A backup from a previous run means that run never got to restore the
        // Dock. It is still hidden, and the backup is still what to restore.
        if self.config.borrow().dock_backup.is_some() {
            return;
        }
        match dock::hide() {
            Ok(backup) => {
                self.config.borrow_mut().dock_backup = Some(backup);
                self.save();
            }
            Err(e) => {
                self.config.borrow_mut().hide_system_dock = false;
                self.save();
                self.complain("The Dock could not be hidden.", &e.to_string());
            }
        }
    }

    fn restore_dock(&self) {
        let Some(backup) = self.config.borrow().dock_backup else { return };
        match dock::restore(backup) {
            Ok(()) => {
                self.config.borrow_mut().dock_backup = None;
                self.save();
            }
            Err(e) => eprintln!("macstart: cannot restore the Dock: {e}"),
        }
    }

    pub fn toggle_login_item(&self) {
        let service = login_service();
        // SAFETY: no preconditions.
        let result = unsafe {
            if starts_at_login() {
                service.unregisterAndReturnError()
            } else {
                service.registerAndReturnError()
            }
        };
        if let Err(e) = result {
            let reason = e.localizedDescription().to_string();
            self.complain("The login item could not be changed.", &reason);
        }
        self.update_settings();
    }

    pub fn complain(&self, message: &str, detail: &str) {
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str(message));
        alert.setInformativeText(&NSString::from_str(detail));
        NSApplication::sharedApplication(self.mtm).activate();
        alert.runModal();
    }
}

pub fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    s.chars().take(max - 1).chain(['…']).collect()
}
