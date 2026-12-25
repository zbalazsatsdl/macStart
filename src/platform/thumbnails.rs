//! Pictures of windows through ScreenCaptureKit. Needs Screen Recording.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hasher};
use std::ptr::NonNull;
use std::sync::{Arc, LazyLock, Mutex};

use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetBytesPerRow,
    CGBitmapContextGetData, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess,
};
use objc2_foundation::NSError;
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration,
};

use crate::geometry::Rect;
use crate::model::WindowId;
use crate::ui::icons;
use crate::watch::Frame;

pub fn is_allowed() -> bool {
    CGPreflightScreenCaptureAccess()
}

pub fn request_access() {
    CGRequestScreenCaptureAccess();
}

/// A finished capture on its way to another thread.
pub struct Image(pub CFRetained<CGImage>);
// SAFETY: a CGImage is immutable, and Core Foundation reference counts are
// atomic.
unsafe impl Send for Image {}

impl Image {
    /// A copy in the color space of the panels, with a number that stands for its
    /// looks. The original keeps much more graphics memory, and has to be
    /// converted each time it is drawn.
    pub fn compact(&self, wide: bool) -> Option<(Image, u64)> {
        let (width, height) = (CGImage::width(Some(&self.0)), CGImage::height(Some(&self.0)));
        let canvas = icons::canvas(width, height, wide)?;
        let all = CGRect::new(CGPoint::ZERO, CGSize::new(width as f64, height as f64));
        CGContext::draw_image(Some(&canvas), all, Some(&self.0));
        let bytes = CGBitmapContextGetBytesPerRow(Some(&canvas)) * height;
        let data = CGBitmapContextGetData(Some(&canvas)).cast::<u8>();
        if data.is_null() {
            return None;
        }
        let mut hasher = DefaultHasher::new();
        // SAFETY: the canvas has that many bytes and is not drawn on meanwhile.
        hasher.write(unsafe { std::slice::from_raw_parts(data, bytes) });
        Some((Image(CGBitmapContextCreateImage(Some(&canvas))?), hasher.finish()))
    }

    /// The brightness of each pixel.
    pub fn gray(&self) -> Option<Frame> {
        let (width, height) = (CGImage::width(Some(&self.0)), CGImage::height(Some(&self.0)));
        let mut pixels = vec![0u8; width * height];
        let space = CGColorSpace::new_device_gray()?;
        // SAFETY: the buffer has one byte per pixel and outlives the context.
        unsafe {
            let context = CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                width,
                height,
                8,
                width,
                Some(&space),
                CGImageAlphaInfo::None.0,
            )?;
            let all = CGRect::new(CGPoint::ZERO, CGSize::new(width as f64, height as f64));
            CGContext::draw_image(Some(&context), all, Some(&self.0));
        }
        Some(Frame { width, pixels })
    }
}

type Deliver = Arc<dyn Fn(Option<Image>) + Send + Sync>;

/// A picture to take.
pub struct Shot {
    window: WindowId,
    /// Relative to the window's top left corner. Everything if there is none.
    part: Option<Rect>,
    /// The largest size in pixels.
    max: (f64, f64),
    deliver: Deliver,
}

impl Shot {
    /// `deliver` runs once, on any thread. It gets `None` if the window cannot be
    /// captured.
    pub fn new(
        window: WindowId,
        part: Option<Rect>,
        max: (f64, f64),
        deliver: impl Fn(Option<Image>) + Send + Sync + 'static,
    ) -> Self {
        Self { window, part, max, deliver: Arc::new(deliver) }
    }
}

struct Filter(Retained<SCContentFilter>);
// SAFETY: never changed after it was made, and ScreenCaptureKit itself uses it
// on other threads.
unsafe impl Send for Filter {}

/// Looking up a window costs several times more than capturing it. A filter
/// keeps working when its window changes its size.
static FILTERS: LazyLock<Mutex<HashMap<WindowId, Filter>>> = LazyLock::new(Mutex::default);

fn filter(window: WindowId) -> Option<Retained<SCContentFilter>> {
    FILTERS.lock().unwrap().get(&window).map(|f| f.0.clone())
}

/// Takes pictures of windows in the visible Spaces.
pub fn capture(shots: Vec<Shot>) {
    let (known, unknown): (Vec<_>, Vec<_>) =
        shots.into_iter().partition(|s| filter(s.window).is_some());
    known.iter().for_each(take);
    if unknown.is_empty() {
        return;
    }
    let found = RcBlock::new(move |content: *mut SCShareableContent, _: *mut NSError| {
        // SAFETY: null or valid for the duration of the call.
        if let Some(content) = unsafe { content.as_ref() } {
            let windows = unsafe { content.windows() };
            let mut filters = FILTERS.lock().unwrap();
            // Window numbers are not used again, so drop those that are gone.
            filters.retain(|id, _| windows.iter().any(|w| unsafe { w.windowID() } == *id));
            for window in windows.iter() {
                // SAFETY: plain property getter and initializer.
                unsafe {
                    let id = window.windowID();
                    if unknown.iter().any(|s| s.window == id) {
                        let new = SCContentFilter::alloc();
                        let new = SCContentFilter::initWithDesktopIndependentWindow(new, &window);
                        filters.insert(id, Filter(new));
                    }
                }
            }
        }
        unknown.iter().for_each(take);
    });
    // SAFETY: the block matches the documented signature.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, false, &found,
        );
    }
}

fn take(shot: &Shot) {
    let deliver = shot.deliver.clone();
    let id = shot.window;
    let Some(filter) = filter(id) else {
        deliver(None);
        return;
    };
    let done = RcBlock::new(move |image: *mut CGImage, _: *mut NSError| {
        let image = NonNull::new(image);
        if image.is_none() {
            FILTERS.lock().unwrap().remove(&id);
        }
        // SAFETY: valid for the duration of the call, so retain it.
        deliver(image.map(|i| Image(unsafe { CFRetained::retain(i) })));
    });
    // SAFETY: plain property accessors and a block of the documented signature.
    unsafe {
        let size = shot.part.map_or_else(|| filter.contentRect().size, |p| CGSize::new(p.w, p.h));
        let size = CGSize::new(size.width.max(1.0), size.height.max(1.0));
        let scale = (shot.max.0 / size.width).min(shot.max.1 / size.height);
        let config = SCStreamConfiguration::new();
        config.setWidth((size.width * scale).ceil() as usize);
        config.setHeight((size.height * scale).ceil() as usize);
        config.setScalesToFit(true);
        config.setShowsCursor(false);
        config.setIgnoreShadowsSingleWindow(true);
        if let Some(p) = shot.part {
            config.setSourceRect(CGRect::new(CGPoint::new(p.x, p.y), size));
        }
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            &filter,
            &config,
            Some(&done),
        );
    }
}
