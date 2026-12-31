//! Everything that talks to macOS about other applications.

pub mod ax;
pub mod cpu;
pub mod dock;
pub mod events;
pub mod files;
pub mod hotkeys;
pub mod spotlight;
pub mod system;
mod tabs;
pub mod thumbnails;
pub mod titles;
pub mod window_server;
pub mod worker;

use std::ffi::CStr;

/// Tells macOS how urgent the work of this thread is from now on. What nobody
/// waits for goes to the efficiency cores, where it takes far less energy.
fn hurry(yes: bool) {
    const USER_INITIATED: u32 = 0x19;
    const UTILITY: u32 = 0x11;
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
    }
    // SAFETY: these are two of the documented classes, and only this thread changes.
    unsafe { pthread_set_qos_class_self_np(if yes { USER_INITIATED } else { UTILITY }, 0) };
}

/// Looks up a function that has no public header. Every caller must cope with
/// `None`, since Apple may remove these at any time.
///
/// # Safety
/// `F` must be a function pointer type matching the symbol's real signature.
unsafe fn private_symbol<F: Copy>(image: Option<&CStr>, name: &CStr) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<*mut libc::c_void>()) };
    let handle = match image {
        Some(path) => unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY) },
        None => libc::RTLD_DEFAULT,
    };
    if handle.is_null() {
        return None;
    }
    let symbol = unsafe { libc::dlsym(handle, name.as_ptr()) };
    (!symbol.is_null()).then(|| unsafe { std::mem::transmute_copy(&symbol) })
}
