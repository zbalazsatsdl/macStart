//! Shortcuts that work in every app, through Carbon's hot keys. They need no
//! permission, and their keys do not reach the app in front.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;

use objc2_app_kit::NSEventModifierFlags;

/// The virtual key codes of the digit row, 1 to 9 and then 0. They stand for
/// places on the keyboard, so they are the same with every layout.
const DIGITS: [u32; 10] = [18, 19, 20, 21, 23, 22, 26, 28, 25, 29];

type Status = i32;
/// An `EventTargetRef`, `EventHandlerRef`, `EventRef`, `EventHotKeyRef` or
/// `EventHandlerCallRef`, none of which is looked into.
type Ref = *mut c_void;
type Handler = unsafe extern "C" fn(Ref, Ref, *mut c_void) -> Status;

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetEventDispatcherTarget() -> Ref;
    fn InstallEventHandler(
        target: Ref,
        handler: Handler,
        count: libc::c_ulong,
        types: *const EventType,
        data: *mut c_void,
        out: *mut Ref,
    ) -> Status;
    fn RemoveEventHandler(handler: Ref) -> Status;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: Ref,
        options: u32,
        out: *mut Ref,
    ) -> Status;
    fn UnregisterEventHotKey(key: Ref) -> Status;
    fn GetEventParameter(
        event: Ref,
        name: u32,
        wanted_type: u32,
        actual_type: *mut u32,
        size: libc::c_ulong,
        actual_size: *mut libc::c_ulong,
        data: *mut c_void,
    ) -> Status;
}

const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
/// Tells our hot keys from those of others.
const SIGNATURE: u32 = u32::from_be_bytes(*b"MSta");
/// Without this, macOS would accept a key that another app has, and both would
/// act on it.
const EXCLUSIVE: u32 = 1;
const NOT_HANDLED: Status = -9874;

static PRESSED: OnceLock<fn(usize)> = OnceLock::new();

unsafe extern "C" fn received(_: Ref, event: Ref, _: *mut c_void) -> Status {
    let mut key = HotKeyId { signature: 0, id: 0 };
    // SAFETY: the event is the one being handled, and `key` has the size and the
    // layout of the type that is asked for.
    let status = unsafe {
        GetEventParameter(
            event,
            DIRECT_OBJECT,
            HOT_KEY_ID,
            null_mut(),
            size_of::<HotKeyId>() as libc::c_ulong,
            null_mut(),
            (&raw mut key).cast(),
        )
    };
    match PRESSED.get() {
        Some(pressed) if status == 0 && key.signature == SIGNATURE => {
            pressed(key.id as usize);
            0
        }
        _ => NOT_HANDLED,
    }
}

/// Carbon numbers the modifiers differently.
fn carbon(modifiers: NSEventModifierFlags) -> u32 {
    [
        (NSEventModifierFlags::Command, 1 << 8),
        (NSEventModifierFlags::Shift, 1 << 9),
        (NSEventModifierFlags::Option, 1 << 11),
        (NSEventModifierFlags::Control, 1 << 12),
    ]
    .into_iter()
    .filter(|(flag, _)| modifiers.contains(*flag))
    .fold(0, |all, (_, bit)| all | bit)
}

/// The ten digits, registered with one set of modifiers until this is dropped.
/// Only for the main thread, as Carbon is.
pub struct HotKeys {
    handler: Ref,
    keys: [Option<Ref>; 10],
}

impl HotKeys {
    /// `pressed` is called on the main thread with the place of the digit, from
    /// 0 for "1" to 9 for "0". Keys that macOS refuses are reported and left out.
    pub fn register(modifiers: NSEventModifierFlags, pressed: fn(usize)) -> Option<Self> {
        _ = PRESSED.set(pressed);
        let types = [EventType { class: KEYBOARD, kind: HOT_KEY_PRESSED }];
        let mut handler = null_mut();
        // SAFETY: the dispatcher target lives as long as the process, the list
        // has the length that is given and is copied, and the handler needs no
        // data.
        let status = unsafe {
            let target = GetEventDispatcherTarget();
            InstallEventHandler(target, received, 1, types.as_ptr(), null_mut(), &mut handler)
        };
        if status != 0 {
            eprintln!("macstart: cannot listen for the number keys (error {status})");
            return None;
        }
        let modifiers = carbon(modifiers);
        let keys = std::array::from_fn(|i| {
            let id = HotKeyId { signature: SIGNATURE, id: i as u32 };
            let mut key = null_mut();
            // SAFETY: as above. `key` receives the new reference.
            let status = unsafe {
                let target = GetEventDispatcherTarget();
                RegisterEventHotKey(DIGITS[i], modifiers, id, target, EXCLUSIVE, &mut key)
            };
            if status != 0 {
                let digit = (i + 1) % 10;
                eprintln!("macstart: cannot use the number key {digit} (error {status})");
            }
            (status == 0).then_some(key)
        });
        Some(Self { handler, keys })
    }

    /// The keys that work, as bits: the lowest one for "1".
    pub fn working(&self) -> u16 {
        let bits = self.keys.iter().enumerate().filter(|(_, key)| key.is_some());
        bits.fold(0, |all, (i, _)| all | 1 << i)
    }
}

impl Drop for HotKeys {
    fn drop(&mut self) {
        // SAFETY: each reference was returned on success, and is given back once.
        unsafe {
            for key in self.keys.into_iter().flatten() {
                UnregisterEventHotKey(key);
            }
            RemoveEventHandler(self.handler);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_are_translated_for_carbon() {
        use NSEventModifierFlags as Flags;
        assert_eq!(carbon(Flags::Control | Flags::Option), 0x1800);
        assert_eq!(carbon(Flags::Option), 0x800);
        assert_eq!(carbon(Flags::Option | Flags::Command), 0x900);
        assert_eq!(carbon(Flags::CapsLock), 0);
    }
}
