//! Shapes and pictures that the window server puts together.
//!
//! The bar is made of these instead of being drawn. Moving a layer costs next to
//! nothing. Drawing fills bitmaps, and a view that is drawn with every frame
//! makes Core Animation set aside about 50 MB for that.

use std::cell::{Cell, RefCell};
use std::ptr::null;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSColor;
use objc2_core_foundation::CGAffineTransform;
use objc2_core_graphics::{CGColor, CGImage, CGMutablePath};
use objc2_foundation::{NSArray, NSNumber, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CAGradientLayer, CALayer, CAShapeLayer, CATransaction};

use super::draw;
use crate::geometry::Rect;
use crate::penguin::Line;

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
    turn: Cell<(f64, bool)>,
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
            turn: Cell::new((0.0, false)),
        }
    }

    fn put(&self, frame: Rect) {
        if self.frame.replace(frame) != frame {
            // The frame of a layer that is turned is that of its outline, so it
            // cannot be set.
            let (x, y) = frame.center();
            self.layer.setBounds(NSRect::new(NSPoint::ZERO, NSSize::new(frame.w, frame.h)));
            self.layer.setPosition(NSPoint::new(x, y));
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

    /// Turns the layer clockwise around its middle. `mirrored` swaps left and right
    /// before that.
    pub fn turn(&self, degrees: f64, mirrored: bool) {
        if self.turn.replace((degrees, mirrored)) != (degrees, mirrored) {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let x = if mirrored { -1.0 } else { 1.0 };
            self.layer.setAffineTransform(CGAffineTransform {
                a: x * cos,
                b: x * sin,
                c: -sin,
                d: cos,
                tx: 0.0,
                ty: 0.0,
            });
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

/// A shape of any form in the coordinates of its parent. The window server draws it,
/// so that it can change with every frame.
pub struct Shape {
    layer: Retained<CAShapeLayer>,
    lines: RefCell<Vec<Line>>,
    opacity: Cell<f32>,
    density: Cell<f64>,
}

impl Shape {
    /// Adds a filled shape to `parent`. It is empty at first.
    pub fn filled(parent: &CALayer, order: f64, color: &NSColor) -> Self {
        let shape = Self::new();
        shape.layer.setFillColor(Some(&color.CGColor()));
        shape.layer.setZPosition(order);
        parent.addSublayer(&shape.layer);
        shape
    }

    /// The same for a line.
    pub fn line(parent: &CALayer, order: f64, color: &NSColor, width: f64) -> Self {
        let shape = Self::filled(parent, order, color);
        shape.layer.setFillColor(None);
        shape.layer.setStrokeColor(Some(&color.CGColor()));
        shape.layer.setLineWidth(width);
        shape
    }

    /// A black one without a parent.
    fn new() -> Self {
        Self {
            layer: CAShapeLayer::new(),
            lines: RefCell::default(),
            // These are what a new layer has.
            opacity: Cell::new(1.0),
            density: Cell::new(1.0),
        }
    }

    /// Shows what these lines enclose, or the lines themselves.
    pub fn show(&self, lines: Vec<Line>, opacity: f64, density: f64) {
        if self.density.replace(density) != density {
            self.layer.setContentsScale(density);
        }
        let opacity = opacity as f32;
        if self.opacity.replace(opacity) != opacity {
            self.layer.setOpacity(opacity);
        }
        if *self.lines.borrow() == lines {
            return;
        }
        let path = CGMutablePath::new();
        for line in &lines {
            for (i, (x, y)) in line.iter().enumerate() {
                // SAFETY: a missing transform is allowed, and every line starts with
                // a move.
                unsafe {
                    if i == 0 {
                        CGMutablePath::move_to_point(Some(&path), null(), *x, *y);
                    } else {
                        CGMutablePath::add_line_to_point(Some(&path), null(), *x, *y);
                    }
                }
            }
        }
        self.layer.setPath(Some(&path));
        self.lines.replace(lines);
    }

    pub fn hide(&self) {
        if !self.lines.borrow().is_empty() {
            self.lines.borrow_mut().clear();
            self.layer.setPath(None);
        }
    }
}

impl Drop for Shape {
    fn drop(&mut self) {
        self.layer.removeFromSuperlayer();
    }
}

/// A shape that is filled with colors that go over into each other from top to
/// bottom.
pub struct Wash {
    layer: Retained<CAGradientLayer>,
    shape: Shape,
    stops: RefCell<Vec<f64>>,
    frame: Cell<Rect>,
    opacity: Cell<f32>,
}

impl Wash {
    pub fn on(parent: &CALayer, order: f64, colors: &[Retained<NSColor>]) -> Self {
        let (layer, shape) = (CAGradientLayer::new(), Shape::new());
        layer.setZPosition(order);
        let colors: Vec<_> = colors.iter().map(|color| color.CGColor()).collect();
        let colors: Vec<&AnyObject> = colors.iter().map(|color| CGColor::as_ref(color)).collect();
        // SAFETY: these are colors, and the shape belongs to no other layer.
        unsafe {
            layer.setColors(Some(&NSArray::from_slice(&colors)));
            layer.setMask(Some(&shape.layer));
        }
        parent.addSublayer(&layer);
        Self {
            layer,
            shape,
            stops: RefCell::default(),
            frame: Cell::default(),
            opacity: Cell::new(1.0),
        }
    }

    /// Fills what `line` encloses. `stops` are the heights of the colors.
    pub fn show(&self, line: Line, stops: &[f64], opacity: f64, density: f64) {
        let (Some(top), Some(bottom)) = (stops.first(), stops.last()) else { return };
        let left = line.iter().map(|p| p.0).fold(f64::MAX, f64::min);
        let right = line.iter().map(|p| p.0).fold(f64::MIN, f64::max);
        let frame = Rect::new(left, *top, right - left, bottom - top);
        if self.frame.replace(frame) != frame {
            self.layer.setFrame(draw::ns(frame));
        }
        let shares: Vec<f64> = stops.iter().map(|y| (y - top) / frame.h).collect();
        if *self.stops.borrow() != shares {
            let numbers: Vec<_> = shares.iter().map(|share| NSNumber::new_f64(*share)).collect();
            self.layer.setLocations(Some(&NSArray::from_retained_slice(&numbers)));
            self.stops.replace(shares);
        }
        let opacity = opacity as f32;
        if self.opacity.replace(opacity) != opacity {
            self.layer.setOpacity(opacity);
        }
        let line = line.into_iter().map(|(x, y)| (x - left, y - top)).collect();
        self.shape.show(vec![line], 1.0, density);
    }

    pub fn hide(&self) {
        self.shape.hide();
    }
}

impl Drop for Wash {
    fn drop(&mut self) {
        self.layer.removeFromSuperlayer();
    }
}

/// Puts the layers in `parent` in their order. The window server goes by that order,
/// but a picture that is drawn without it goes by who was added first.
pub fn sort(parent: &CALayer) {
    // SAFETY: the layers are put back where they were.
    unsafe {
        let Some(layers) = parent.sublayers() else { return };
        let mut layers = layers.to_vec();
        layers.sort_by(|a, b| a.zPosition().total_cmp(&b.zPosition()));
        parent.setSublayers(Some(&NSArray::from_retained_slice(&layers)));
    }
}

/// Layers animate every change on their own, unless they are told not to.
pub fn at_once(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}
