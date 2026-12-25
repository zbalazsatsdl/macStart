//! The window server's list of surfaces, and which Space each one is in.

use std::collections::{HashMap, HashSet};
use std::ptr::NonNull;

use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, ConcreteType,
};
use objc2_core_graphics::{
    CGEventSource, CGEventSourceStateID, CGEventType, CGMouseButton, CGWindowListCopyWindowInfo,
    CGWindowListOption, kCGWindowAlpha, kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer,
    kCGWindowName, kCGWindowNumber, kCGWindowOwnerPID,
};

use super::private_symbol;
use crate::geometry::Rect;
use crate::model::{Pid, RawWindow, SpaceState, WindowId, plausible_size};

type Dict = CFDictionary<CFString, CFType>;

fn get<T: ConcreteType>(dict: &Dict, key: &CFString) -> Option<CFRetained<T>> {
    dict.get(key)?.downcast::<T>().ok()
}

fn number(dict: &Dict, key: &CFString) -> Option<f64> {
    get::<CFNumber>(dict, key)?.as_f64()
}

/// All layer-0 surfaces of the given processes, front to back.
pub fn windows(pids: &HashSet<Pid>, spaces: &Spaces) -> (Vec<RawWindow>, HashSet<Pid>) {
    let options = CGWindowListOption::OptionAll | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else {
        return Default::default();
    };
    // SAFETY: documented to be an array of dictionaries with string keys.
    let list: CFRetained<CFArray<Dict>> = unsafe { CFRetained::cast_unchecked(list) };
    let visible_spaces = spaces.visible();
    let mut strangers = HashSet::new();
    let known = list.iter().filter_map(|w| {
        let pid = owner(&w)?;
        if !pids.contains(&pid) {
            strangers.insert(pid);
            return None;
        }
        parse(&w, pid, spaces, visible_spaces.as_ref())
    });
    let known = known.collect();
    (known, strangers)
}

/// The process of a window in the normal layer.
fn owner(w: &Dict) -> Option<Pid> {
    // SAFETY: these are constant strings.
    let (k_pid, k_layer) = unsafe { (kCGWindowOwnerPID, kCGWindowLayer) };
    (number(w, k_layer)? == 0.0).then_some(number(w, k_pid)? as Pid)
}

fn parse(w: &Dict, pid: Pid, spaces: &Spaces, visible: Option<&HashSet<i64>>) -> Option<RawWindow> {
    // SAFETY: these are constant strings.
    let (k_id, k_alpha, k_on, k_name, k_bounds) = unsafe {
        (kCGWindowNumber, kCGWindowAlpha, kCGWindowIsOnscreen, kCGWindowName, kCGWindowBounds)
    };
    let bounds = get::<CFDictionary>(w, k_bounds)?;
    // SAFETY: a CGRect dictionary representation maps strings to numbers.
    let bounds: CFRetained<Dict> = unsafe { CFRetained::cast_unchecked(bounds) };
    let side = |name| number(&bounds, &CFString::from_static_str(name));
    let id = number(w, k_id)? as WindowId;
    let bounds = Rect::new(side("X")?, side("Y")?, side("Width")?, side("Height")?);
    let on_screen = get::<CFBoolean>(w, k_on).is_some_and(|b| b.as_bool());
    let space = if on_screen {
        SpaceState::Visible
    } else if plausible_size(&bounds) {
        spaces.state(id, visible)
    } else {
        // Not worth a round trip: most surfaces are tiny leftovers.
        SpaceState::Unknown
    };
    Some(RawWindow {
        id,
        pid,
        bounds,
        on_screen,
        alpha: number(w, k_alpha).unwrap_or(1.0),
        name: get::<CFString>(w, k_name).map(|s| s.to_string()),
        space,
    })
}

/// Whether the left mouse button is held, i.e. a window may be mid-drag.
pub fn mouse_is_down() -> bool {
    CGEventSource::button_state(CGEventSourceStateID::CombinedSessionState, CGMouseButton::Left)
}

/// Seconds since the last key press, click or pointer movement.
pub fn idle_seconds() -> f64 {
    const ANY_INPUT: CGEventType = CGEventType(!0);
    let state = CGEventSourceStateID::CombinedSessionState;
    CGEventSource::seconds_since_last_event_type(state, ANY_INPUT)
}

type ConnectionFn = unsafe extern "C" fn() -> i32;
type WindowSpacesFn = unsafe extern "C" fn(i32, i32, *const CFArray) -> *mut CFArray;
type DisplaySpacesFn = unsafe extern "C" fn(i32) -> *mut CFArray;

/// Read-only access to Mission Control's Spaces through SkyLight, which is
/// private. If it is missing, every state is `Unknown`.
pub struct Spaces(Option<Functions>);

struct Functions {
    connection: i32,
    window_spaces: WindowSpacesFn,
    display_spaces: DisplaySpacesFn,
}

impl Spaces {
    pub fn connect() -> Self {
        let image = Some(c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight");
        // SAFETY: the signatures are those used by other window managers and
        // were checked against macOS 27.3.
        Self(unsafe {
            (|| {
                let connection: ConnectionFn = private_symbol(image, c"CGSMainConnectionID")?;
                Some(Functions {
                    connection: connection(),
                    window_spaces: private_symbol(image, c"CGSCopySpacesForWindows")?,
                    display_spaces: private_symbol(image, c"CGSCopyManagedDisplaySpaces")?,
                })
            })()
        })
    }

    /// The Spaces currently showing, one per monitor.
    fn visible(&self) -> Option<HashSet<i64>> {
        let f = self.0.as_ref()?;
        // SAFETY: returns a +1 array of dictionaries, or null.
        let displays: CFRetained<CFArray<Dict>> = unsafe {
            let list = NonNull::new((f.display_spaces)(f.connection))?;
            CFRetained::cast_unchecked(CFRetained::from_raw(list))
        };
        let current = CFString::from_static_str("Current Space");
        let id = CFString::from_static_str("id64");
        let ids: HashSet<i64> = displays
            .iter()
            .filter_map(|d| {
                let space = get::<CFDictionary>(&d, &current)?;
                // SAFETY: a property list dictionary has string keys.
                let space: CFRetained<Dict> = unsafe { CFRetained::cast_unchecked(space) };
                get::<CFNumber>(&space, &id)?.as_i64()
            })
            .collect();
        (!ids.is_empty()).then_some(ids)
    }

    fn state(&self, window: WindowId, visible: Option<&HashSet<i64>>) -> SpaceState {
        const ALL_SPACES: i32 = 7;
        let (Some(f), Some(visible)) = (self.0.as_ref(), visible) else {
            return SpaceState::Unknown;
        };
        let ids = CFArray::from_retained_objects(&[CFNumber::new_i64(window.into())]);
        // SAFETY: takes an array of window numbers, returns a +1 array of
        // Space numbers, or null.
        let spaces: CFRetained<CFArray<CFNumber>> = unsafe {
            let ids: *const CFArray<CFNumber> = &*ids;
            match NonNull::new((f.window_spaces)(f.connection, ALL_SPACES, ids.cast())) {
                Some(list) => CFRetained::cast_unchecked(CFRetained::from_raw(list)),
                None => return SpaceState::Unknown,
            }
        };
        if spaces.is_empty() {
            SpaceState::Nowhere
        } else if spaces.iter().any(|s| s.as_i64().is_some_and(|s| visible.contains(&s))) {
            SpaceState::Visible
        } else {
            SpaceState::Elsewhere
        }
    }
}

/// Moves all windows aside, like the "Show Desktop" gesture.
pub fn toggle_show_desktop() {
    type NotifyFn = unsafe extern "C" fn(*const CFString, i32);
    // SAFETY: private but long-standing. The notification name is a string and
    // the second argument is unused.
    if let Some(notify) = unsafe { private_symbol::<NotifyFn>(None, c"CoreDockSendNotification") } {
        let name = CFString::from_static_str("com.apple.showdesktop.awake");
        unsafe { notify(&*name, 0) };
    }
}

/// A fingerprint of each app's surfaces, to notice when anything about them
/// changed since last time.
pub fn signatures(windows: &[RawWindow]) -> HashMap<Pid, u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut by_pid: HashMap<Pid, DefaultHasher> = HashMap::new();
    for w in windows {
        let h = by_pid.entry(w.pid).or_default();
        (w.id, w.on_screen, w.space).hash(h);
        for side in [w.bounds.x, w.bounds.y, w.bounds.w, w.bounds.h] {
            side.to_bits().hash(h);
        }
    }
    by_pid.into_iter().map(|(pid, h)| (pid, h.finish())).collect()
}
