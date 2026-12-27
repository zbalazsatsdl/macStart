//! Shapes and pictures that the window server puts together.
//!
//! The bar is made of these instead of being drawn. Moving a layer costs next to
//! nothing. Drawing fills bitmaps, and a view that is drawn with every frame
//! makes Core Animation set aside about 50 MB for that.

use std::cell::{Cell, RefCell};
use std::ptr::null;

use objc2::rc::Retained;
use objc2_app_kit::NSColor;
use objc2_core_graphics::{CGColor, CGImage};
use objc2_quartz_core::{CALayer, CATransaction};

use super::draw;
use crate::geometry::Rect;

/// A layer that leaves its parent when it is dropped. Remembers what it looks
/// like, because most calls change nothing. Everything that is set makes the
/// window server put the bar together again, even if it is the same as before.
pub struct Layer {
    layer: Retained<CALayer>,
    hidden: Cell<bool>,
    frame: Cell<Rect>,
    /// Kept alive by the layer.
    picture: Cell<*const CGImage>,
    radius: Cell<f64>,
    fill: RefCell<Option<Retained<CGColor>>>,
    line: RefCell<Option<Retained<CGColor>>>,
    opacity: Cell<f32>,
    order: Cell<f64>,
}

/// Remembers a color, and returns it if it is another one than before.
fn news(last: &RefCell<Option<Retained<CGColor>>>, color: &NSColor) -> Option<Retained<CGColor>> {
    let color = color.CGColor();
    let same = CGColor::equal_to_color(last.borrow().as_deref(), Some(&color));
    (!same).then(|| {
        last.replace(Some(color.clone()));
        color
    })
}

impl Layer {
    /// Adds a layer on top of the others in `parent`. It is hidden at first.
    pub fn on(parent: &CALayer) -> Self {
        let layer = CALayer::new();
        layer.setHidden(true);
        parent.addSublayer(&layer);
        Self {
            layer,
            hidden: Cell::new(true),
            frame: Cell::default(),
            picture: Cell::new(null()),
            // These are what a new layer has.
            radius: Cell::new(0.0),
            fill: RefCell::new(None),
            line: RefCell::new(None),
            opacity: Cell::new(1.0),
            order: Cell::new(0.0),
        }
    }

    fn put(&self, frame: Rect) {
        if self.frame.replace(frame) != frame {
            self.layer.setFrame(draw::ns(frame));
        }
        if self.hidden.replace(false) {
            self.layer.setHidden(false);
        }
    }

    fn round(&self, radius: f64) {
        if self.radius.replace(radius) != radius {
            self.layer.setCornerRadius(radius);
        }
    }

    pub fn hide(&self) {
        if !self.hidden.replace(true) {
            self.layer.setHidden(true);
        }
    }

    /// Shows a filled shape with round corners.
    pub fn fill(&self, frame: Rect, radius: f64, color: &NSColor) {
        self.put(frame);
        self.round(radius);
        if let Some(color) = news(&self.fill, color) {
            self.layer.setBackgroundColor(Some(&color));
        }
    }

    /// Shows a line of width 1 just inside the edge, over anything else that the
    /// layer has.
    pub fn outline(&self, frame: Rect, radius: f64, color: &NSColor) {
        self.put(frame);
        self.round(radius);
        if let Some(color) = news(&self.line, color) {
            self.layer.setBorderWidth(1.0);
            self.layer.setBorderColor(Some(&color));
        }
    }

    /// Stretches a picture over the layer, inside of its round corners.
    pub fn picture(&self, frame: Rect, picture: &CGImage) {
        self.put(frame);
        if self.picture.replace(picture) != std::ptr::from_ref(picture) {
            self.layer.setMasksToBounds(true);
            // SAFETY: images are among the documented contents.
            unsafe { self.layer.setContents(Some(picture.as_ref())) };
        }
    }

    pub fn opacity(&self, opacity: f64) {
        let opacity = opacity as f32;
        if self.opacity.replace(opacity) != opacity {
            self.layer.setOpacity(opacity);
        }
    }

    /// Layers with a higher number are in front.
    pub fn order(&self, z: f64) {
        if self.order.replace(z) != z {
            self.layer.setZPosition(z);
        }
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.layer.removeFromSuperlayer();
    }
}

/// Layers animate every change on their own, unless they are told not to.
pub fn at_once(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}
