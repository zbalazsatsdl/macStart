//! Number keys for the bar, like Win+1 to Win+9: a modifier with a digit acts on
//! a button of the bar that the user is working on, and holding the modifier
//! shows which button has which digit. The rules about buttons are in `layout`.

use std::ptr::NonNull;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSWorkspace};
use objc2_foundation::NSTimer;

use crate::app::{self, Controller, controller};
use crate::config::NumberKeys;
use crate::layout::{self, Press};
use crate::model::DisplayId;
use crate::platform::ax;
use crate::platform::hotkeys::HotKeys;

/// The modifiers are held this long before the digits show.
const HOLD: Duration = Duration::from_millis(200);
/// A release can go unnoticed, so the modifiers are checked this often while the
/// digits show.
const CHECK: f64 = 0.2;
/// A window that has not come to the front by now will not.
const FORGET: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Numbers {
    /// The setting that is in force, and whether the app was trusted when the
    /// monitors were made. Without trust they hear nothing from other apps.
    /// Nothing is in force before the first look.
    synced: Option<(NumberKeys, bool)>,
    keys: Option<HotKeys>,
    monitors: Vec<Retained<AnyObject>>,
    /// The modifiers are down, but not for long enough yet.
    waiting: bool,
    /// Makes a scheduled showing void.
    hold: u64,
    /// Runs while the digits show.
    check: Option<Retained<NSTimer>>,
    /// What the last digit raised or minimized, until the snapshot shows it.
    press: Option<(Press, Instant)>,
}

impl Numbers {
    fn in_force(&self) -> NumberKeys {
        self.synced.map_or(NumberKeys::Off, |(keys, _)| keys)
    }
}

fn modifiers(keys: NumberKeys) -> Option<NSEventModifierFlags> {
    use NSEventModifierFlags as Flags;
    match keys {
        NumberKeys::Off => None,
        NumberKeys::ControlOption => Some(Flags::Control | Flags::Option),
        NumberKeys::Option => Some(Flags::Option),
        NumberKeys::OptionCommand => Some(Flags::Option | Flags::Command),
    }
}

/// Whether exactly the chosen modifiers are down. Caps Lock does not count.
fn held(keys: NumberKeys, flags: NSEventModifierFlags) -> bool {
    use NSEventModifierFlags as Flags;
    let counted = Flags::Shift | Flags::Control | Flags::Option | Flags::Command | Flags::Function;
    modifiers(keys).is_some_and(|wanted| flags & counted == wanted)
}

/// VoiceOver uses Control and Option for itself.
fn usable(chosen: NumberKeys, voice_over: bool) -> NumberKeys {
    match chosen {
        NumberKeys::ControlOption if voice_over => NumberKeys::Off,
        other => other,
    }
}

/// Hears about modifiers, both while another app is in front and while MacStart
/// is.
fn monitor() -> Vec<Retained<AnyObject>> {
    fn heard(event: NonNull<NSEvent>) {
        if let Some(app) = controller() {
            // SAFETY: the event lives while the monitor's block runs.
            app.modifiers_changed(unsafe { event.as_ref() }.modifierFlags());
        }
    }
    let mask = NSEventMask::FlagsChanged;
    let global = RcBlock::new(heard);
    let local = RcBlock::new(|event: NonNull<NSEvent>| {
        heard(event);
        event.as_ptr()
    });
    // SAFETY: the local block returns the event that it was given.
    let local = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) };
    let global = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global);
    [global, local].into_iter().flatten().collect()
}

impl Controller {
    /// Registers or gives up the keys as the setting and VoiceOver ask for.
    /// Calling it again changes nothing.
    pub fn sync_number_keys(&self) {
        let chosen = self.config.borrow().number_keys;
        let voice_over = NSWorkspace::sharedWorkspace().isVoiceOverEnabled();
        let wanted = (usable(chosen, voice_over), ax::is_trusted());
        let before = self.numbers.borrow().in_force();
        if self.numbers.borrow().synced == Some(wanted) {
            return;
        }
        self.numbers.borrow_mut().synced = Some(wanted);
        if before != wanted.0 {
            self.hide_numbers();
            // The old ones have to go before the same keys can be had again.
            drop(self.numbers.borrow_mut().keys.take());
            let keys = modifiers(wanted.0).and_then(|modifiers| {
                HotKeys::register(modifiers, |digit| {
                    if let Some(app) = controller() {
                        app.number_pressed(digit);
                    }
                })
            });
            self.numbers.borrow_mut().keys = keys;
        }
        for old in std::mem::take(&mut self.numbers.borrow_mut().monitors) {
            // SAFETY: it came from adding a monitor, and is removed only once.
            unsafe { NSEvent::removeMonitor(&old) };
        }
        if wanted.0 != NumberKeys::Off {
            self.numbers.borrow_mut().monitors = monitor();
        }
    }

    fn holds_modifiers(&self, flags: NSEventModifierFlags) -> bool {
        held(self.numbers.borrow().in_force(), flags)
    }

    fn modifiers_changed(&self, flags: NSEventModifierFlags) {
        if !self.holds_modifiers(flags) {
            self.hide_numbers();
            return;
        }
        let hold = {
            let mut numbers = self.numbers.borrow_mut();
            if numbers.waiting || numbers.check.is_some() {
                return;
            }
            numbers.waiting = true;
            numbers.hold += 1;
            numbers.hold
        };
        app::later(HOLD, move |app| {
            if app.numbers.borrow().hold == hold {
                app.show_numbers();
            }
        });
    }

    fn show_numbers(&self) {
        self.numbers.borrow_mut().waiting = false;
        if !self.holds_modifiers(NSEvent::modifierFlags_class()) {
            return;
        }
        let check = app::repeat(CHECK, |app| {
            if app.holds_modifiers(NSEvent::modifierFlags_class()) {
                app.follow_numbers();
            } else {
                app.hide_numbers();
            }
        });
        self.numbers.borrow_mut().check = Some(check);
        self.follow_numbers();
    }

    fn hide_numbers(&self) {
        let check = {
            let mut numbers = self.numbers.borrow_mut();
            numbers.waiting = false;
            numbers.hold += 1;
            numbers.check.take()
        };
        if let Some(check) = check {
            check.invalidate();
            self.bars().iter().for_each(|bar| bar.view.set_numbers(None));
        }
    }

    /// While the digits show, keeps them on the bar that the user works on.
    pub fn follow_numbers(&self) {
        let working = {
            let numbers = self.numbers.borrow();
            if numbers.check.is_none() {
                return;
            }
            numbers.keys.as_ref().map_or(0, HotKeys::working)
        };
        let target = self.number_display();
        for bar in self.bars() {
            bar.view.set_numbers((Some(bar.display) == target).then_some(working));
        }
    }

    /// The monitor whose bar the digits are for.
    fn number_display(&self) -> Option<DisplayId> {
        let pointer = self.display_at(NSEvent::mouseLocation());
        let snapshot = self.snapshot.borrow().clone();
        layout::keyboard_display(&snapshot, pointer, &app::displays(self.mtm))
    }

    /// A digit was pressed with the modifiers: 0 for "1", 9 for "0".
    fn number_pressed(&self, place: usize) {
        if self.bars().iter().any(|bar| bar.view.is_dragging()) {
            return;
        }
        let Some(display) = self.number_display() else { return };
        let Some(item) = self.view(display).and_then(|view| view.numbered(place)) else { return };
        self.acknowledge(&item);
        let snapshot = self.snapshot.borrow().clone();
        let last = self.numbers.borrow_mut().press.take();
        let last = last
            .filter(|(press, at)| at.elapsed() < FORGET && press.is_ahead_of(&snapshot))
            .map(|(press, _)| press);
        let partner = self.partner(display, &item, layout::in_front(&snapshot, last.as_ref()));
        let click = partner
            .map_or_else(|| layout::press(&item, &snapshot, last.as_ref()), layout::Click::Raise);
        let press = Press::after(&click, last, &snapshot);
        self.numbers.borrow_mut().press = press.map(|press| (press, Instant::now()));
        self.carry_out(display, &item, click);
    }

    /// Drops the memory of the last digit once a snapshot has caught up with it,
    /// or something else happened.
    pub fn check_number_press(&self) {
        let snapshot = self.snapshot.borrow().clone();
        let mut numbers = self.numbers.borrow_mut();
        if numbers.press.as_ref().is_some_and(|(press, _)| !press.is_ahead_of(&snapshot)) {
            numbers.press = None;
        }
    }

    /// Something else acted on a window, so what a digit did no longer counts.
    pub fn forget_number_press(&self) {
        self.numbers.borrow_mut().press = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use NSEventModifierFlags as Flags;

    #[test]
    fn only_exactly_the_chosen_modifiers_count() {
        let both = Flags::Control | Flags::Option;
        assert!(held(NumberKeys::ControlOption, both));
        assert!(held(NumberKeys::ControlOption, both | Flags::CapsLock));
        assert!(!held(NumberKeys::ControlOption, both | Flags::Command));
        assert!(!held(NumberKeys::ControlOption, both | Flags::Shift));
        assert!(!held(NumberKeys::ControlOption, Flags::Option));
        assert!(held(NumberKeys::Option, Flags::Option));
        assert!(!held(NumberKeys::Option, both));
        assert!(held(NumberKeys::OptionCommand, Flags::Option | Flags::Command));
        assert!(!held(NumberKeys::Off, Flags::empty()));
    }

    #[test]
    fn the_default_keys_are_registered_at_the_first_look() {
        assert_ne!(Numbers::default().in_force(), NumberKeys::default());
    }

    #[test]
    fn voice_over_keeps_control_option_for_itself() {
        assert_eq!(usable(NumberKeys::ControlOption, true), NumberKeys::Off);
        assert_eq!(usable(NumberKeys::ControlOption, false), NumberKeys::ControlOption);
        assert_eq!(usable(NumberKeys::Option, true), NumberKeys::Option);
    }
}
