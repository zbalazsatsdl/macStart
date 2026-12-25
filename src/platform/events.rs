//! Announcements by the window server about the windows of all apps. They are
//! private, like the Spaces, and other window managers rely on them too. Without
//! them MacStart has to go through all windows twice a second.

use std::ffi::c_void;
use std::sync::OnceLock;

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;

use super::private_symbol;
use crate::model::WindowId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A window is being moved or resized. Comes with every frame of that.
    Moved,
    /// Windows came, went or changed their order, or another Space is showing.
    Changed,
}

type Received = extern "C" fn(u32, *const c_void, usize, *const c_void, i32);
type ConnectionFn = unsafe extern "C" fn() -> i32;
type RegisterFn = unsafe extern "C" fn(i32, Received, u32, *const c_void) -> i32;
type RequestFn = unsafe extern "C" fn(i32, *const WindowId, i32) -> i32;

const MOVED: u32 = 806;
const RESIZED: u32 = 807;
/// Closed, reordered, shown, hidden, added to a Space, removed from one, another
/// Space showing, another app in front.
const CHANGES: [u32; 8] = [804, 808, 815, 816, 1325, 1326, 1401, 1508];

static HANDLER: OnceLock<fn(Event)> = OnceLock::new();
static REQUEST: OnceLock<(i32, RequestFn)> = OnceLock::new();

extern "C" fn received(event: u32, _: *const c_void, _: usize, _: *const c_void, _: i32) {
    let Some(handler) = HANDLER.get() else { return };
    let event = if matches!(event, MOVED | RESIZED) { Event::Moved } else { Event::Changed };
    if MainThreadMarker::new().is_some() {
        handler(event);
    } else {
        DispatchQueue::main().exec_async(move || handler(event));
    }
}

/// Has `handler` called on the main thread from now on. Returns whether macOS
/// agreed to that.
pub fn subscribe(handler: fn(Event)) -> bool {
    let image = Some(c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight");
    // SAFETY: the signatures are those used by other window managers and were
    // checked against macOS 27.3.
    unsafe {
        let connection = private_symbol::<ConnectionFn>(image, c"SLSMainConnectionID");
        let register = private_symbol::<RegisterFn>(image, c"SLSRegisterConnectionNotifyProc");
        let request = private_symbol::<RequestFn>(image, c"SLSRequestNotificationsForWindows");
        let (Some(connection), Some(register), Some(request)) = (connection, register, request)
        else {
            return false;
        };
        let connection = connection();
        _ = HANDLER.set(handler);
        _ = REQUEST.set((connection, request));
        [MOVED, RESIZED]
            .iter()
            .chain(&CHANGES)
            .all(|event| register(connection, received, *event, std::ptr::null()) == 0)
    }
}

/// Chooses the windows to hear about. Only new windows and Spaces are announced
/// without that.
pub fn follow(windows: &[WindowId]) {
    if let Some((connection, request)) = REQUEST.get() {
        // SAFETY: as in `subscribe`. The list is copied.
        unsafe { request(*connection, windows.as_ptr(), windows.len() as i32) };
    }
}
