//! The visible parts: one bar per monitor, a shared flyout, and menus.

pub mod bar;
pub mod draw;
pub mod flyout;
pub mod ghost;
pub mod hint;
pub mod icons;
pub mod layers;
pub mod lazy;
pub mod map;
pub mod menu;
pub mod penguin;
pub mod picker;
pub mod settings;
pub mod stats;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAutoresizingMaskOptions as Resizing, NSBackingStoreType, NSColor, NSGlassEffectView,
    NSGlassEffectViewStyle, NSPanel, NSView, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_core_graphics::{CGWindowLevelForKey, CGWindowLevelKey};
use objc2_foundation::{NSPoint, NSRect, NSSize};

/// What a panel of glass is for.
enum Glass {
    /// The glass fills the panel. Frosted, so that text stays readable.
    Flyout { radius: f64 },
    /// The content puts the glass where it wants it. As transparent as glass
    /// gets.
    Bar,
}

/// A borderless panel of Liquid Glass that never takes focus, on every Space
/// except full-screen ones. `content` is drawn over the glass.
///
/// This is the system's own material, so it follows the appearance chosen in
/// System Settings.
fn glass_panel(
    mtm: MainThreadMarker,
    content: &NSView,
    glass: Glass,
) -> (Retained<NSPanel>, Retained<NSGlassEffectView>) {
    let fill = Resizing::ViewWidthSizable | Resizing::ViewHeightSizable;
    let (style, radius, resizing) = match glass {
        Glass::Flyout { radius } => (NSGlassEffectViewStyle::Regular, radius, fill),
        Glass::Bar => (NSGlassEffectViewStyle::Clear, 0.0, Resizing::ViewNotSizable),
    };
    // Any size will do, as long as it is not empty: resizing is relative.
    let frame = NSRect::new(NSPoint::ZERO, NSSize::new(100.0, 100.0));
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        frame,
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    make_overlay(&panel);
    panel.setLevel(CGWindowLevelForKey(CGWindowLevelKey::DockWindowLevelKey) as isize);

    let root = NSView::initWithFrame(NSView::alloc(mtm), frame);
    let back = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(mtm), frame);
    back.setStyle(style);
    back.setCornerRadius(radius);
    back.setAutoresizingMask(resizing);
    content.setFrame(frame);
    content.setAutoresizingMask(fill);
    root.addSubview(&back);
    root.addSubview(content);
    panel.setContentView(Some(&root));
    (panel, back)
}

/// Where a panel of this size goes: above a button, but not off the screen. All in
/// AppKit screen coordinates.
fn above(button: NSRect, screen: NSRect, (w, h): (f64, f64)) -> NSRect {
    const GAP: f64 = 8.0;
    let center = button.origin.x + button.size.width / 2.0;
    let left = screen.origin.x + GAP;
    let right = screen.origin.x + screen.size.width - GAP - w;
    let x = (center - w / 2.0).min(right).max(left).round();
    let y = button.origin.y + button.size.height + GAP;
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// Sets a panel up to show nothing but its content, on top of everything and
/// without taking the focus from the app in front.
fn make_overlay(panel: &NSPanel) {
    // SAFETY: panels are owned by a `Retained`, so closing must not release.
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
    panel.setLevel(CGWindowLevelForKey(CGWindowLevelKey::PopUpMenuWindowLevelKey) as isize);
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::FullScreenNone,
    );
    panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
    panel.setHidesOnDeactivate(false);
    panel.setOpaque(false);
    panel.setHasShadow(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setColorSpace(Some(&icons::color_space(panel.mtm())));
}
