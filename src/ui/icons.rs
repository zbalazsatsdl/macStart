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
    NSColor, NSColorSpace, NSDisplayGamut, NSGraphicsContext, NSImage, NSImageNameCaution,
    NSImageNameTrashEmpty, NSImageNameTrashFull, NSImageSymbolConfiguration, NSScreen, NSWorkspace,
};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage,
    CGImageAlphaInfo, CGImageByteOrderInfo, kCGColorSpaceDisplayP3, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSSize, NSString};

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
fn drawing((w, h): (f64, f64), density: f64, draw: impl FnOnce(Rect)) -> Option<Picture> {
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
