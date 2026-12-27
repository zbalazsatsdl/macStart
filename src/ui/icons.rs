//! Icons of apps, drawn once per size.
//!
//! The system's own icon images are matched to the colors of the monitor each
//! time they are drawn. That is slow, and its tables take megabytes. So MacStart
//! keeps plain bitmaps in the color space of its panels.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::{AllocAnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSBezierPath, NSColor, NSColorSpace, NSDisplayGamut, NSGradient, NSGradientDrawingOptions,
    NSGraphicsContext, NSImage, NSImageNameCaution, NSImageNameTrashEmpty, NSImageNameTrashFull,
    NSImageSymbolConfiguration, NSScreen, NSWorkspace,
};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage,
    CGImageAlphaInfo, CGImageByteOrderInfo, kCGColorSpaceDisplayP3, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSPoint, NSSize, NSString};

use super::draw;
use crate::geometry::Rect;

pub type Picture = CFRetained<CGImage>;

/// Pictures that are not the icon of a file. They go where a path would.
pub const START: &str = "macstart:start";
pub const WARNING: &str = "macstart:warning";
pub const TRASH: &str = "macstart:trash";
pub const FULL_TRASH: &str = "macstart:full-trash";

fn built_in(name: &str) -> Option<Retained<NSImage>> {
    // SAFETY: constant strings.
    let system = unsafe {
        match name {
            WARNING => NSImageNameCaution,
            TRASH => NSImageNameTrashEmpty,
            FULL_TRASH => NSImageNameTrashFull,
            _ => return None,
        }
    };
    NSImage::imageNamed(system)
}

#[derive(Default)]
struct Cache {
    /// By path and size in pixels.
    icons: HashMap<(String, usize), Picture>,
    /// Small drawings by their name, with their size in points.
    stamps: HashMap<String, (Picture, (f64, f64))>,
    symbols: HashMap<String, Option<Retained<NSImage>>>,
    since: Option<Instant>,
    wide: bool,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
}

/// The color space for panels: a wide one only if a monitor can show it.
pub fn color_space(mtm: MainThreadMarker) -> Retained<NSColorSpace> {
    let mut screens = NSScreen::screens(mtm).into_iter();
    let wide = screens.any(|s| s.canRepresentDisplayGamut(NSDisplayGamut::P3));
    CACHE.with_borrow_mut(|cache| {
        if cache.wide != wide {
            *cache = Cache { wide, ..Cache::default() };
        }
    });
    if wide { NSColorSpace::displayP3ColorSpace() } else { NSColorSpace::sRGBColorSpace() }
}

/// The same color space for bitmaps, on any thread.
pub fn bitmap_space(wide: bool) -> Option<CFRetained<CGColorSpace>> {
    // SAFETY: constant strings.
    let name = unsafe { if wide { kCGColorSpaceDisplayP3 } else { kCGColorSpaceSRGB } };
    CGColorSpace::with_name(Some(name))
}

pub fn is_wide() -> bool {
    CACHE.with_borrow(|cache| cache.wide)
}

/// A bitmap to draw on, in the format that the window server uses itself.
pub fn canvas(width: usize, height: usize, wide: bool) -> Option<CFRetained<CGContext>> {
    let format = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    let space = bitmap_space(wide)?;
    // SAFETY: Core Graphics allocates the memory itself.
    unsafe { CGBitmapContextCreate(null_mut(), width, height, 8, 0, Some(&space), format) }
}

/// Forgets all icons, because they may look different now.
pub fn clear() {
    CACHE.with_borrow_mut(|cache| {
        cache.icons.clear();
        cache.stamps.clear();
        cache.since = None;
    });
}

/// Icons can change with an update of their app, which nobody announces.
pub fn clear_old() {
    const KEEP: Duration = Duration::from_secs(600);
    if CACHE.with_borrow(|c| c.since.is_some_and(|t| t.elapsed() > KEEP)) {
        clear();
    }
}

/// The Apple logo as in the menu bar, on a black tile the size of an app's icon.
fn start(all: Rect) {
    let tile = all.inset(all.w * 0.098, all.h * 0.098);
    draw::fill(tile, tile.w * 0.226, &NSColor::blackColor());
    if let Some(logo) = symbol("apple.logo") {
        draw::image(&logo, all.inset(all.w * 0.15, all.h * 0.15), 1.0);
    }
}

/// A jar with the icons of apps in it. The lid is lifted if it is open.
pub fn jar(apps: &[String], open: bool, size: f64, density: f64) -> Option<Picture> {
    let pixels = (size * density).ceil().max(1.0) as usize;
    let key = (format!("macstart:jar {open} {}", apps.join("\n")), pixels);
    if let Some(icon) = CACHE.with_borrow(|cache| cache.icons.get(&key).cloned()) {
        return Some(icon);
    }
    let side = pixels as f64;
    let icon = drawing((side, side), 1.0, |all| draw_jar(all.w, apps, open))?;
    CACHE.with_borrow_mut(|cache| cache.icons.insert(key, icon.clone()));
    Some(icon)
}

fn draw_jar(side: f64, apps: &[String], open: bool) {
    let part = |x: f64, y: f64, w: f64, h: f64| Rect::new(x * side, y * side, w * side, h * side);
    let color = |r, g, b, a| NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a);
    let body = part(0.16, 0.25, 0.68, 0.65);
    draw::fill(body, 0.15 * side, &color(0.55, 0.78, 1.0, 0.28));
    let places: &[(f64, f64, f64)] = match apps.len() {
        0 => &[],
        1 => &[(0.29, 0.38, 0.42)],
        2 => &[(0.19, 0.50, 0.33), (0.48, 0.50, 0.33)],
        3 => &[(0.34, 0.30, 0.31), (0.20, 0.56, 0.31), (0.49, 0.56, 0.31)],
        _ => &[(0.21, 0.30, 0.30), (0.49, 0.30, 0.30), (0.21, 0.57, 0.30), (0.49, 0.57, 0.30)],
    };
    for (app, (x, y, size)) in apps.iter().zip(places) {
        let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(app));
        // While the windows are out, only a shadow of them is left.
        draw::image(&icon, part(*x, *y, *size, *size), if open { 0.3 } else { 1.0 });
    }
    let line = 0.035 * side;
    let glass = color(0.62, 0.82, 1.0, 0.95);
    draw::ring(body.inset(line / 2.0, line / 2.0), 0.14 * side, line, &glass);
    draw::fill(part(0.23, 0.36, 0.04, 0.26), 0.02 * side, &color(1.0, 1.0, 1.0, 0.55));
    let lid = |w: f64| {
        draw::fill(part(0.22, 0.12, w, 0.13), 0.045 * side, &color(0.80, 0.55, 0.30, 1.0));
        draw::fill(part(0.22, 0.205, w, 0.03), 0.0, &color(0.60, 0.38, 0.18, 1.0));
    };
    if open {
        // It still rests on the jar at its left end. A bit shorter looks turned away.
        draw::tilted(9.0, (0.22 * side, 0.25 * side), || lid(0.50));
    } else {
        lid(0.56);
    }
}

/// Threads that hang from the top left corner of a square.
pub fn draw_cobweb(all: Rect) {
    let side = all.w;
    let at = |angle: f64, distance: f64| {
        let angle = angle.to_radians();
        NSPoint::new(all.x + angle.cos() * distance * side, all.y + angle.sin() * distance * side)
    };
    const THREADS: [(f64, f64); 5] =
        [(0.0, 0.98), (24.0, 0.86), (46.0, 0.95), (68.0, 0.80), (90.0, 0.95)];
    let path = NSBezierPath::bezierPath();
    for (angle, length) in THREADS {
        path.moveToPoint(at(angle, 0.0));
        path.lineToPoint(at(angle, length));
    }
    for ring in [0.3, 0.52, 0.76] {
        for pair in THREADS.windows(2) {
            let (a, b) = (at(pair[0].0, ring * pair[0].1), at(pair[1].0, ring * pair[1].1));
            // They sag towards the corner.
            let sag = at((pair[0].0 + pair[1].0) / 2.0, ring * 0.72);
            path.moveToPoint(a);
            path.curveToPoint_controlPoint1_controlPoint2(b, sag, sag);
        }
    }
    // Dark and light, so that it shows on every icon.
    for (color, width) in [
        (NSColor::blackColor().colorWithAlphaComponent(0.45), 0.07),
        (NSColor::whiteColor().colorWithAlphaComponent(0.95), 0.03),
    ] {
        color.setStroke();
        path.setLineWidth(width * side);
        path.stroke();
    }
}

/// A glow that is strongest in the middle and gone at the edges.
pub fn draw_glow(all: Rect) {
    let hot = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.42, 0.05, 1.0);
    let cold = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.12, 0.0, 0.0);
    let glow = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &hot, &cold);
    let center = NSPoint::new(all.center().0, all.center().1);
    if let Some(glow) = glow {
        glow.drawFromCenter_radius_toCenter_radius_options(
            center,
            all.w * 0.26,
            center,
            all.w / 2.0,
            NSGradientDrawingOptions::DrawsBeforeStartingLocation,
        );
    }
}

/// An app's icon for `size` points on a monitor with `density` pixels per point.
/// An app without a known path gets the system's generic icon.
pub fn picture(path: Option<&str>, size: f64, density: f64) -> Option<Picture> {
    let pixels = (size * density).ceil().max(1.0) as usize;
    let path = path.unwrap_or("");
    let key = (path.to_owned(), pixels);
    if let Some(icon) = CACHE.with_borrow(|cache| cache.icons.get(&key).cloned()) {
        return Some(icon);
    }
    // AppKit may call back while it draws, so nothing is borrowed here.
    let side = pixels as f64;
    let icon = if path == START {
        drawing((side, side), 1.0, start)?
    } else {
        let file = || NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
        let icon = built_in(path).unwrap_or_else(file);
        drawing((side, side), 1.0, |all| draw::image(&icon, all, 1.0))?
    };
    CACHE.with_borrow_mut(|cache| {
        cache.since.get_or_insert_with(Instant::now);
        cache.icons.insert(key, icon.clone());
    });
    Some(icon)
}

/// Draws an app's icon into `rect` of the current view. `size` is the size in
/// points to prepare it for, which should be the same for many calls.
pub fn draw(path: Option<&str>, size: f64, rect: Rect) {
    let Some(context) = NSGraphicsContext::currentContext() else { return };
    let density = CGContext::ctm(Some(&context.CGContext())).a.abs().max(1.0);
    if let Some(icon) = picture(path, size, density) {
        let icon = NSImage::initWithCGImage_size(NSImage::alloc(), &icon, NSSize::ZERO);
        draw::image(&icon, rect, 1.0);
    }
}

/// A small drawing that is made once for each `name`. `size` says how large it is
/// in points, and is returned along with it.
pub fn stamp(
    name: String,
    density: f64,
    size: impl FnOnce() -> (f64, f64),
    draw: impl FnOnce(Rect),
) -> Option<(Picture, (f64, f64))> {
    if let Some(stamp) = CACHE.with_borrow(|cache| cache.stamps.get(&name).cloned()) {
        return Some(stamp);
    }
    let size = size();
    let stamp = (drawing(size, density, draw)?, size);
    CACHE.with_borrow_mut(|cache| cache.stamps.insert(name, stamp.clone()));
    Some(stamp)
}

/// Runs `draw` like in a flipped view of this size.
pub fn drawing((w, h): (f64, f64), density: f64, draw: impl FnOnce(Rect)) -> Option<Picture> {
    let height = (h * density).ceil();
    let canvas = canvas((w * density).ceil() as usize, height as usize, is_wide())?;
    CGContext::translate_ctm(Some(&canvas), 0.0, height);
    CGContext::scale_ctm(Some(&canvas), density, -density);
    let before = NSGraphicsContext::currentContext();
    let context = NSGraphicsContext::graphicsContextWithCGContext_flipped(&canvas, true);
    NSGraphicsContext::setCurrentContext(Some(&context));
    draw(Rect::new(0.0, 0.0, w, h));
    NSGraphicsContext::setCurrentContext(before.as_deref());
    CGBitmapContextCreateImage(Some(&canvas))
}

/// One of the system's symbols, in white.
pub fn symbol(name: &str) -> Option<Retained<NSImage>> {
    CACHE.with_borrow_mut(|cache| {
        let make = || {
            let name = NSString::from_str(name);
            let color = NSColor::whiteColor();
            let color = NSImageSymbolConfiguration::configurationWithHierarchicalColor(&color);
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None)?
                .imageWithSymbolConfiguration(&color)
        };
        cache.symbols.entry(name.to_owned()).or_insert_with(make).clone()
    })
}
