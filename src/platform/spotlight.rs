//! Opening Spotlight. There is no function for that, so this presses its keys.

use objc2_core_graphics::{
    CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUserDefaults, ns_string};

/// A key and the modifiers that go with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shortcut {
    key: u16,
    modifiers: u64,
}

/// Command and the space bar, unless the user has chosen something else. Whoever
/// turned Spotlight's shortcut off most likely has another launcher there.
const USUAL: Shortcut = Shortcut { key: 49, modifiers: CGEventFlags::MaskCommand.0 };

/// Reads "Show Spotlight search" from the keyboard settings.
fn chosen() -> Option<Shortcut> {
    let settings = NSUserDefaults::standardUserDefaults()
        .persistentDomainForName(ns_string!("com.apple.symbolichotkeys"))?;
    let child = |parent: &NSDictionary, key: &NSString| {
        // SAFETY: dictionaries in a property list have string keys.
        let parent: &NSDictionary<NSString> = unsafe { parent.cast_unchecked() };
        parent.objectForKey(key)
    };
    // SAFETY: only the type of the values is forgotten.
    let settings: &NSDictionary = unsafe { settings.cast_unchecked() };
    let keys = child(settings, ns_string!("AppleSymbolicHotKeys"))?.downcast().ok()?;
    let entry = child(&keys, ns_string!("64"))?.downcast().ok()?;
    let enabled = child(&entry, ns_string!("enabled"))?.downcast::<NSNumber>().ok()?;
    let value = child(&entry, ns_string!("value"))?.downcast().ok()?;
    let numbers = child(&value, ns_string!("parameters"))?.downcast::<NSArray>().ok()?;
    let numbers: Vec<i64> =
        numbers.iter().filter_map(|n| Some(n.downcast::<NSNumber>().ok()?.as_i64())).collect();
    parse(enabled.as_bool(), &numbers)
}

/// The numbers are a character, a key and its modifiers.
fn parse(enabled: bool, numbers: &[i64]) -> Option<Shortcut> {
    match numbers {
        [_, key, modifiers] if enabled => Some(Shortcut {
            key: (*key).try_into().ok()?,
            modifiers: (*modifiers).try_into().ok()?,
        }),
        _ => None,
    }
}

/// Opens Spotlight, or closes it if it is open. Needs the Accessibility
/// permission.
pub fn toggle() {
    let Shortcut { key, modifiers } = chosen().unwrap_or(USUAL);
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState);
    for down in [true, false] {
        let event = CGEvent::new_keyboard_event(source.as_deref(), key, down);
        CGEvent::set_flags(event.as_deref(), CGEventFlags(modifiers));
        CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_of_the_users_own_is_understood() {
        let option_space = Shortcut { key: 49, modifiers: CGEventFlags::MaskAlternate.0 };
        assert_eq!(parse(true, &[32, 49, 524_288]), Some(option_space));
        assert_eq!(parse(false, &[32, 49, 1_048_576]), None);
        assert_eq!(parse(true, &[65535, -1, 0]), None);
        assert_eq!(parse(true, &[]), None);
    }
}
