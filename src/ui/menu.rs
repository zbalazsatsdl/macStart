//! Context menus. Entries carry a value, so a menu stays correct even if the
//! bar changes while it is open.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSControlStateValueOn, NSMenu, NSMenuItem, NSView, NSWorkspace};
use objc2_foundation::{NSFileManager, NSObject, NSPoint, NSSize, NSString};

use crate::app;
use crate::model::{DisplayId, Pid, Window, WindowId};

#[derive(Clone, Debug)]
pub enum Action {
    Open {
        key: String,
        path: Option<String>,
    },
    Raise(Window),
    CloseWindows(Vec<Window>),
    Pin(String),
    Unpin(String),
    ShowInFinder(String),
    OpenFile(String),
    NewJar(DisplayId, Vec<Window>),
    FillJar(u64, Vec<Window>),
    ToggleJar(u64),
    TakeOut(u64, WindowId),
    RenameJar(u64),
    BreakJar(u64),
    AddFolder,
    RemoveFolder(String),
    ShowTrash(bool),
    OpenTrash,
    EmptyTrash,
    AllowAccessibility,
    HideWarning,
    Hide(Vec<Pid>),
    Quit(Vec<Pid>),
    /// Start or stop watching a window, or a slice of it.
    Watch(Window, Option<u64>),
    ChooseSlice(Window, DisplayId),
    RemoveSlice(u64),
    /// Pair the second window with the first, or part them.
    Pair(Window, Window),
    Unpair(WindowId),
    Move {
        windows: Vec<Window>,
        from: DisplayId,
        to: DisplayId,
    },
    Swap(DisplayId, DisplayId),
    Sweep,
    Settings,
    QuitMacStart,
}

pub enum Entry {
    Action {
        title: String,
        action: Action,
        checked: bool,
    },
    /// Opens a file, by its path.
    File(String),
    /// Cannot be chosen.
    Note(String),
    Submenu(String, Vec<Entry>),
    Separator,
}

impl Entry {
    pub fn new(title: impl Into<String>, action: Action) -> Self {
        Self::checked(title, action, false)
    }

    pub fn checked(title: impl Into<String>, action: Action, checked: bool) -> Self {
        Self::Action { title: title.into(), action, checked }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MacStartMenuTarget"]
    #[ivars = RefCell<Option<Action>>]
    struct Target;

    impl Target {
        #[unsafe(method(pick:))]
        fn pick(&self, _sender: Option<&AnyObject>) {
            let action = self.ivars().borrow().clone();
            if let (Some(action), Some(app)) = (action, app::controller()) {
                app.perform(action);
            }
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker, action: Action) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(Some(action)));
        // SAFETY: plain NSObject init.
        unsafe { msg_send![super(this), init] }
    }
}

/// Has the item perform an action. Menu items do not retain their target, so
/// `targets` has to outlive the menu.
fn connect(item: &NSMenuItem, action: Action, targets: &mut Vec<Retained<Target>>) {
    let target = Target::new(item.mtm(), action);
    // SAFETY: the target outlives the menu, and `pick:` takes one object
    // argument, as actions do.
    unsafe {
        item.setTarget(Some(&target));
        item.setAction(Some(sel!(pick:)));
    }
    targets.push(target);
}

fn build(
    entries: Vec<Entry>,
    mtm: MainThreadMarker,
    targets: &mut Vec<Retained<Target>>,
) -> Retained<NSMenu> {
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for entry in entries {
        let item = |title: &str| {
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(title));
            item
        };
        let item: Retained<NSMenuItem> = match entry {
            Entry::Separator => NSMenuItem::separatorItem(mtm),
            Entry::Note(title) => {
                let item = item(&title);
                item.setEnabled(false);
                item
            }
            Entry::Submenu(title, entries) => {
                let item = item(&title);
                item.setSubmenu(Some(&build(entries, mtm, targets)));
                item
            }
            Entry::File(path) => {
                let file = NSString::from_str(&path);
                let name = NSFileManager::defaultManager().displayNameAtPath(&file);
                let item = item(&app::shorten(&name.to_string(), 60));
                let icon = NSWorkspace::sharedWorkspace().iconForFile(&file);
                icon.setSize(NSSize::new(16.0, 16.0));
                item.setImage(Some(&icon));
                connect(&item, Action::OpenFile(path), targets);
                item
            }
            Entry::Action { title, action, checked } => {
                let item = item(&title);
                connect(&item, action, targets);
                if checked {
                    item.setState(NSControlStateValueOn);
                }
                item
            }
        };
        menu.addItem(&item);
    }
    menu
}

/// Shows the menu above the point (`x`, `y`) of a flipped view. Returns when it
/// closes.
pub fn show(entries: Vec<Entry>, view: &NSView, x: f64, y: f64) {
    let mut targets = vec![];
    let menu = build(entries, view.mtm(), &mut targets);
    let size = menu.size();
    let origin = NSPoint::new(x - size.width / 2.0, y - size.height - 6.0);
    menu.popUpMenuPositioningItem_atLocation_inView(None, origin, Some(view));
}
