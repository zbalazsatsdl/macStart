//! Drawing helpers for flipped views.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBezierPath, NSColor, NSColorSpace, NSCompositingOperation, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSGraphicsContext, NSImage, NSLineBreakMode,
    NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSStringDrawing, NSTextAlignment,
};
use objc2_core_graphics::CGContext;
use objc2_foundation::{NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString};

use super::icons;
use crate::config::Color;
use crate::geometry::Rect;
use crate::pairs::COLORS;

pub fn ns(r: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.w, r.h))
}

/// A color from the settings.
pub fn color(Color { r, g, b }: Color) -> Retained<NSColor> {
    let [r, g, b] = [r, g, b].map(|v| f64::from(v) / 255.0);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)
}

/// Red, green, blue and alpha of a color as it looks right now. Some follow the
/// appearance.
pub fn components(color: &NSColor) -> Option<[f64; 4]> {
    let rgb = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    Some([rgb.redComponent(), rgb.greenComponent(), rgb.blueComponent(), rgb.alphaComponent()])
}

/// The color of the dots of a pair. Blue comes late, as it is close to the line
/// that marks the active app.
pub fn pair_color(index: usize) -> Retained<NSColor> {
    let colors: [fn() -> Retained<NSColor>; COLORS] = [
        NSColor::systemGreenColor,
        NSColor::systemOrangeColor,
        NSColor::systemPinkColor,
        NSColor::systemPurpleColor,
        NSColor::systemYellowColor,
        NSColor::systemTealColor,
        NSColor::systemBrownColor,
        NSColor::systemBlueColor,
    ];
    colors[index % COLORS]()
}

pub fn fill(rect: Rect, radius: f64, color: &NSColor) {
    color.setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ns(rect), radius, radius).fill();
}

/// Draws a line of width 1 just inside the edge of `rect`.
pub fn outline(rect: Rect, radius: f64, color: &NSColor) {
    color.setStroke();
    let (line, radius) = (ns(rect.inset(0.5, 0.5)), (radius - 0.5).max(0.0));
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(line, radius, radius).stroke();
}

/// Draws a line around `rect`, half of it outside.
pub fn ring(rect: Rect, radius: f64, width: f64, color: &NSColor) {
    color.setStroke();
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ns(rect), radius, radius);
    path.setLineWidth(width);
    path.stroke();
}

/// Runs `f`, and shows only what it draws inside of `rect`.
pub fn clipped(rect: Rect, radius: f64, f: impl FnOnce()) {
    NSGraphicsContext::saveGraphicsState_class();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ns(rect), radius, radius).addClip();
    f();
    NSGraphicsContext::restoreGraphicsState_class();
}

/// Runs `f`, and turns what it draws counterclockwise around a point.
pub fn tilted(degrees: f64, (x, y): (f64, f64), f: impl FnOnce()) {
    let Some(context) = NSGraphicsContext::currentContext() else { return };
    let context = context.CGContext();
    NSGraphicsContext::saveGraphicsState_class();
    CGContext::translate_ctm(Some(&context), x, y);
    // The y axis points down here.
    CGContext::rotate_ctm(Some(&context), -degrees.to_radians());
    CGContext::translate_ctm(Some(&context), -x, -y);
    f();
    NSGraphicsContext::restoreGraphicsState_class();
}

/// Draws one of the system's symbols on a disc.
pub fn symbol(name: &str, disc: Rect, background: &NSColor) {
    fill(disc, disc.h / 2.0, background);
    if let Some(symbol) = icons::symbol(name) {
        image(&symbol, disc.inset(disc.w * 0.18, disc.h * 0.18), 1.0);
    }
}

/// Draws a minus sign on a disc. The system's symbol is too thin to be seen at the
/// size of a mark on an icon.
pub fn minus(disc: Rect, background: &NSColor) {
    fill(disc, disc.h / 2.0, background);
    let bar = disc.inset(disc.w * 0.2, disc.h * 0.41);
    fill(bar, bar.h / 2.0, &NSColor::whiteColor());
}

/// Scales the image to fit inside `rect`, keeping its proportions.
pub fn image(image: &NSImage, rect: Rect, alpha: f64) {
    let size = image.size();
    if size.width <= 0.0 || size.height <= 0.0 {
        return;
    }
    let scale = (rect.w / size.width).min(rect.h / size.height);
    let (w, h) = (size.width * scale, size.height * scale);
    let (cx, cy) = rect.center();
    let target = Rect::new(cx - w / 2.0, cy - h / 2.0, w, h);
    // SAFETY: no hints are passed.
    unsafe {
        image.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
            ns(target),
            NSRect::ZERO,
            NSCompositingOperation::SourceOver,
            alpha,
            true,
            None,
        );
    }
}

fn attributes(
    font: &NSFont,
    color: &NSColor,
    alignment: NSTextAlignment,
) -> Retained<NSDictionary<NSAttributedStringKey, AnyObject>> {
    let style = NSMutableParagraphStyle::new();
    style.setAlignment(alignment);
    style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    // SAFETY: constant strings.
    let keys = unsafe {
        [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName]
    };
    let values: [&AnyObject; 3] = [font.as_ref(), color.as_ref(), style.as_ref()];
    NSDictionary::from_slices(&keys, &values)
}

/// Draws one line, vertically centered in `rect`, truncated if it is too long.
pub fn text(s: &str, rect: Rect, font: &NSFont, color: &NSColor, alignment: NSTextAlignment) {
    let height = text_size(s, font).1;
    let line = Rect::new(rect.x, rect.y + (rect.h - height) / 2.0, rect.w, height);
    // SAFETY: the attribute values have the types their keys require.
    unsafe {
        NSString::from_str(s)
            .drawInRect_withAttributes(ns(line), Some(&attributes(font, color, alignment)));
    }
}

pub fn text_size(s: &str, font: &NSFont) -> (f64, f64) {
    let attributes = attributes(font, &NSColor::labelColor(), NSTextAlignment::Left);
    // SAFETY: as in `text`.
    let size = unsafe { NSString::from_str(s).sizeWithAttributes(Some(&attributes)) };
    (size.width.ceil(), size.height.ceil())
}
