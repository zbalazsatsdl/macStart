//! The icon that follows the pointer while windows are carried to another
//! monitor.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSImageScaling, NSImageView, NSPanel, NSWorkspace};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::lazy::Panel;
use super::make_overlay;
use crate::layout::Item;

pub struct Ghost {
    panel: Retained<NSPanel>,
    image: Retained<NSImageView>,
}

impl Panel for Ghost {
    fn new(mtm: MainThreadMarker) -> Self {
        let panel = NSPanel::new(mtm);
        make_overlay(&panel);
        panel.setIgnoresMouseEvents(true);
        panel.setAlphaValue(0.9);
        let image = NSImageView::new(mtm);
        image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        panel.setContentView(Some(&image));
        Self { panel, image }
    }

    fn is_visible(&self) -> bool {
        self.panel.isVisible()
    }
}

impl Ghost {
    /// Shows the icon centered on a point in AppKit screen coordinates.
    pub fn show(&self, item: &Item, at: NSPoint, size: f64) {
        let path = NSString::from_str(item.path.as_deref().unwrap_or(""));
        self.image.setImage(Some(&NSWorkspace::sharedWorkspace().iconForFile(&path)));
        let origin = NSPoint::new(at.x - size / 2.0, at.y - size / 2.0);
        self.panel.setFrame_display(NSRect::new(origin, NSSize::new(size, size)), true);
        if !self.panel.isVisible() {
            self.panel.orderFrontRegardless();
        }
    }

    pub fn hide(&self) {
        self.panel.orderOut(None);
    }
}
