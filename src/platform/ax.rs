//! A small safe layer over the Accessibility API.

use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::sync::{LazyLock, OnceLock};

use objc2_application_services::{
    AXCopyMultipleAttributeOptions, AXError, AXIsProcessTrusted, AXIsProcessTrustedWithOptions,
    AXObserver, AXUIElement, AXValue, AXValueType,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFRetained, CFRunLoop, CFString, CFType, CFURL, CGPoint,
    CGSize, ConcreteType, kCFRunLoopCommonModes,
};
use objc2_core_foundation::{CFRunLoopMode, CFRunLoopSource};

use super::private_symbol;
use crate::geometry::Rect;
use crate::model::{AxWindow, Pid, WindowId};

pub fn is_trusted() -> bool {
    // SAFETY: no preconditions.
    unsafe { AXIsProcessTrusted() }
}

/// Asks macOS to show its "would like to control this computer" dialog.
pub fn request_trust() {
    let key = CFString::from_static_str("AXTrustedCheckOptionPrompt");
    let options = CFDictionary::from_slices(&[&*key], &[CFBoolean::new(true)]);
    // SAFETY: the option dictionary has the documented key and value types.
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) };
}

/// How deep in a window to search for tabs. Those of Chrome are at level 7.
const TAB_BAR_DEPTH: usize = 9;

/// The app did not answer in time, as opposed to answering "no".
#[derive(Debug, PartialEq, Eq)]
pub struct Unresponsive;

/// A bar of tabs as it was when somebody counted.
pub struct TabBar {
    /// The bar and the groups in it, each with how many children it had.
    groups: Vec<(Element, usize)>,
    pub count: usize,
}

impl TabBar {
    /// Whether nothing was added or removed since. Takes one question for each
    /// group, while counting takes one for each tab.
    pub fn is_same(&self) -> Result<bool, Unresponsive> {
        for (group, children) in &self.groups {
            if group.child_count()? != Some(*children) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Counts again. 0 if the bar is gone.
    pub fn recount(&self, unmarked: bool) -> Result<Self, Unresponsive> {
        self.groups[0].0.tabs(unmarked)
    }
}

/// A window or application element. Not `Send`: used on the worker thread only.
#[derive(Clone)]
pub struct Element(CFRetained<AXUIElement>);

impl Element {
    pub fn app(pid: Pid) -> Self {
        // SAFETY: any pid is allowed; calls on a dead one return errors.
        Self(unsafe { AXUIElement::new_application(pid) })
    }

    /// Limits how long any later call from this process may block.
    pub fn set_global_timeout(seconds: f32) {
        // SAFETY: on the system-wide element this sets the process default.
        unsafe { AXUIElement::new_system_wide().set_messaging_timeout(seconds) };
    }

    fn attribute(&self, name: &'static str) -> Result<Option<CFRetained<CFType>>, Unresponsive> {
        let mut value: *const CFType = null();
        let name = CFString::from_static_str(name);
        // SAFETY: `value` is a valid out-pointer and receives a +1 reference.
        let error = unsafe { self.0.copy_attribute_value(&name, NonNull::from(&mut value)) };
        match error {
            AXError::Success => {
                Ok(NonNull::new(value.cast_mut()).map(|v| unsafe { CFRetained::from_raw(v) }))
            }
            AXError::CannotComplete => Err(Unresponsive),
            _ => Ok(None),
        }
    }

    /// Several attributes with a single question, as each one wakes the other app.
    fn attributes<const N: usize>(
        &self,
        names: [&'static str; N],
    ) -> Result<[Option<CFRetained<CFType>>; N], Unresponsive> {
        let list = CFArray::from_retained_objects(&names.map(CFString::from_static_str));
        let mut values: *const CFArray = null();
        // SAFETY: an array of strings, and a valid out-pointer that receives a +1
        // reference.
        let error = unsafe {
            self.0.copy_multiple_attribute_values(
                list.as_opaque(),
                AXCopyMultipleAttributeOptions::empty(),
                NonNull::from(&mut values),
            )
        };
        let mut found = [const { None }; N];
        match (error, NonNull::new(values.cast_mut())) {
            (AXError::Success, Some(values)) => {
                // SAFETY: as above. It has an object for each name. For what the app
                // does not have that is an error, which has a type of its own.
                let values: CFRetained<CFArray<CFType>> =
                    unsafe { CFRetained::cast_unchecked(CFRetained::from_raw(values)) };
                found.iter_mut().zip(values.iter()).for_each(|(f, value)| *f = Some(value));
            }
            (AXError::CannotComplete, _) => return Err(Unresponsive),
            _ => {
                for (f, name) in found.iter_mut().zip(names) {
                    *f = self.attribute(name)?;
                }
            }
        }
        Ok(found)
    }

    fn child_count(&self) -> Result<Option<usize>, Unresponsive> {
        let mut count = 0;
        let name = CFString::from_static_str("AXChildren");
        // SAFETY: a valid out-pointer.
        match unsafe { self.0.attribute_value_count(&name, NonNull::from(&mut count)) } {
            AXError::Success => Ok(usize::try_from(count).ok()),
            AXError::CannotComplete => Err(Unresponsive),
            _ => Ok(None),
        }
    }

    fn get<T: ConcreteType>(
        &self,
        name: &'static str,
    ) -> Result<Option<CFRetained<T>>, Unresponsive> {
        Ok(self.attribute(name)?.and_then(|v| v.downcast::<T>().ok()))
    }

    fn string(&self, name: &'static str) -> Result<Option<String>, Unresponsive> {
        Ok(self.get::<CFString>(name)?.map(|s| s.to_string()))
    }

    fn flag(&self, name: &'static str) -> Result<bool, Unresponsive> {
        Ok(self.get::<CFBoolean>(name)?.is_some_and(|b| b.as_bool()))
    }

    fn elements(&self, name: &'static str) -> Result<Vec<Element>, Unresponsive> {
        let Some(list) = self.get::<CFArray>(name)? else {
            return Ok(vec![]);
        };
        // SAFETY: Accessibility arrays contain CF objects; each is checked.
        let list: CFRetained<CFArray<CFType>> = unsafe { CFRetained::cast_unchecked(list) };
        Ok(list.iter().filter_map(|e| e.downcast::<AXUIElement>().ok()).map(Element).collect())
    }

    fn set(&self, name: &'static str, value: &CFType) -> bool {
        // SAFETY: attribute values are type-checked by the receiving app.
        let error = unsafe { self.0.set_attribute_value(&CFString::from_static_str(name), value) };
        error == AXError::Success
    }

    fn perform(&self, action: &'static str) -> bool {
        // SAFETY: no preconditions.
        let error = unsafe { self.0.perform_action(&CFString::from_static_str(action)) };
        error == AXError::Success
    }

    /// The window server's number for this window.
    fn window_id(&self) -> Option<WindowId> {
        type GetWindow = unsafe extern "C" fn(*const AXUIElement, *mut WindowId) -> AXError;
        // SAFETY: private but used by every macOS window manager.
        static GET_WINDOW: LazyLock<Option<GetWindow>> =
            LazyLock::new(|| unsafe { private_symbol(None, c"_AXUIElementGetWindow") });
        let mut id = 0;
        let error = unsafe { GET_WINDOW.as_ref()?(&*self.0, &mut id) };
        (error == AXError::Success && id != 0).then_some(id)
    }

    /// This app's windows in the visible Spaces, plus its minimized ones.
    pub fn windows(&self) -> Result<Vec<(AxWindow, Element)>, Unresponsive> {
        let mut out = vec![];
        for window in self.elements("AXWindows")? {
            let Some(id) = window.window_id() else { continue };
            let [subrole, title, minimized] =
                window.attributes(["AXSubrole", "AXTitle", "AXMinimized"])?;
            let subrole = text(subrole);
            let minimized = minimized.and_then(|v| v.downcast::<CFBoolean>().ok());
            let info = AxWindow {
                id,
                title: text(title).unwrap_or_default(),
                minimized: minimized.is_some_and(|b| b.as_bool()),
                standard: matches!(
                    subrole.as_deref(),
                    // Some cross-platform toolkits report no useful subrole.
                    None | Some("AXStandardWindow" | "AXDialog" | "AXUnknown")
                ),
            };
            out.push((info, window));
        }
        Ok(out)
    }

    /// Searches a window for its bar of tabs, and counts them. `unmarked` as in
    /// `tabs`. It only looks into what can hold such a bar, so never into a
    /// document or a web page.
    pub fn tab_bar(&self, unmarked: bool) -> Result<Option<TabBar>, Unresponsive> {
        let mut level = vec![self.clone()];
        for _ in 0..TAB_BAR_DEPTH {
            let mut next = vec![];
            for element in level {
                for child in element.elements("AXChildren")? {
                    match child.string("AXRole")?.as_deref() {
                        Some("AXTabGroup") => {
                            let bar = child.tabs(unmarked)?;
                            if bar.count > 0 {
                                return Ok(Some(bar));
                            }
                        }
                        Some("AXGroup" | "AXSplitGroup" | "AXToolbar") => next.push(child),
                        _ => {}
                    }
                }
            }
            level = next;
        }
        Ok(None)
    }

    /// On a bar of tabs: how many there are, also in groups. 0 if the bar is gone.
    /// `unmarked` also counts buttons that do not say that they are tabs.
    fn tabs(&self, unmarked: bool) -> Result<TabBar, Unresponsive> {
        let mut bar = TabBar { groups: vec![], count: 0 };
        let mut groups = vec![self.clone()];
        while let Some(group) = groups.pop() {
            let children = group.elements("AXChildren")?;
            bar.groups.push((group, children.len()));
            for child in children {
                let [role, subrole] = child.attributes(["AXRole", "AXSubrole"])?.map(text);
                match role.as_deref() {
                    Some("AXRadioButton") => {
                        let marked = unmarked || subrole.as_deref() == Some("AXTabButton");
                        bar.count += usize::from(marked);
                    }
                    Some("AXTabGroup" | "AXGroup") => groups.push(child),
                    _ => {}
                }
            }
        }
        Ok(bar)
    }

    pub fn is_minimized(&self) -> bool {
        self.flag("AXMinimized") == Ok(true)
    }

    /// Undoes `minimize`.
    pub fn restore(&self) -> bool {
        self.set("AXMinimized", CFBoolean::new(false))
    }

    pub fn raise(&self) {
        self.restore();
        self.set("AXMain", CFBoolean::new(true));
        self.perform("AXRaise");
    }

    /// On an application element: bring it forward without raising all windows.
    pub fn make_frontmost(&self) -> bool {
        self.set("AXFrontmost", CFBoolean::new(true))
    }

    pub fn minimize(&self) -> bool {
        self.set("AXMinimized", CFBoolean::new(true))
    }

    /// Presses the window's close button, so the app can ask about unsaved work.
    pub fn close(&self) -> bool {
        let button = self.get::<AXUIElement>("AXCloseButton").ok().flatten();
        button.is_some_and(|b| Element(b).perform("AXPress"))
    }

    fn set_value<T>(&self, name: &'static str, kind: AXValueType, mut value: T) -> bool {
        // SAFETY: the callers pass the type that `kind` stands for.
        let value = unsafe { AXValue::new(kind, NonNull::from(&mut value).cast()) };
        value.is_some_and(|v| self.set(name, &v))
    }

    pub fn resize(&self, w: f64, h: f64) -> bool {
        self.set_value("AXSize", AXValueType::CGSize, CGSize::new(w, h))
    }

    /// Moves and resizes the window. Full-screen windows stay as they are.
    pub fn place(&self, frame: &Rect) -> bool {
        if self.flag("AXFullScreen") != Ok(false) {
            return false;
        }
        let origin = CGPoint::new(frame.x, frame.y);
        let go = || self.set_value("AXPosition", AXValueType::CGPoint, origin);
        // macOS limits the size to the monitor a window is on, and may shift the
        // window when the size changes.
        go() && self.resize(frame.w, frame.h) && go()
    }

    /// On the Dock's application element: badge text by application path.
    pub fn dock_badges(&self) -> Result<Vec<(String, String)>, Unresponsive> {
        let mut out = vec![];
        for list in self.elements("AXChildren")? {
            for tile in list.elements("AXChildren")? {
                let Some(badge) = tile.string("AXStatusLabel")?.filter(|b| !b.is_empty()) else {
                    continue;
                };
                let path = tile.get::<CFURL>("AXURL")?.and_then(|u| u.to_file_path());
                if let Some(path) = path {
                    out.push((path.to_string_lossy().trim_end_matches('/').to_owned(), badge));
                }
            }
        }
        Ok(out)
    }
}

fn text(value: Option<CFRetained<CFType>>) -> Option<String> {
    Some(value?.downcast::<CFString>().ok()?.to_string())
}

/// Tells about new window titles of one app until it is dropped.
pub struct TitleObserver(CFRetained<AXObserver>);

// SAFETY: run loops may be changed from any thread, and after it was set up the
// observer is only moved to the main thread to be released there.
unsafe impl Send for TitleObserver {}

/// Runs on the main thread. `refcon` is the process of the app.
unsafe extern "C-unwind" fn title_changed(
    _: NonNull<AXObserver>,
    _: NonNull<AXUIElement>,
    _: NonNull<CFString>,
    refcon: *mut c_void,
) {
    if let Some(changed) = CHANGED.get() {
        changed(refcon.addr() as Pid);
    }
}

static CHANGED: OnceLock<fn(Pid)> = OnceLock::new();

impl TitleObserver {
    /// Has `changed` called on the main thread from now on, always with the same
    /// function. `None` if the app does not take part, or did not answer. Blocks
    /// until it does, like other calls into apps.
    pub fn new(pid: Pid, changed: fn(Pid)) -> Option<Self> {
        _ = CHANGED.set(changed);
        let mut observer = null_mut();
        // SAFETY: the callback has the required signature, and `observer` is a
        // valid out-pointer that receives a +1 reference.
        let error =
            unsafe { AXObserver::create(pid, Some(title_changed), NonNull::from(&mut observer)) };
        if error != AXError::Success {
            return None;
        }
        // SAFETY: as above.
        let observer = unsafe { CFRetained::from_raw(NonNull::new(observer)?) };
        let name = CFString::from_static_str("AXTitleChanged");
        // Notifications of the windows reach the application's element, too.
        // SAFETY: the callback does not follow the pointer, it is a number.
        let error = unsafe {
            let refcon = std::ptr::without_provenance_mut(pid as usize);
            observer.add_notification(&Element::app(pid).0, &name, refcon)
        };
        if error != AXError::Success {
            return None;
        }
        let this = Self(observer);
        this.on_main_loop(CFRunLoop::add_source);
        Some(this)
    }

    fn on_main_loop(&self, f: fn(&CFRunLoop, Option<&CFRunLoopSource>, Option<&CFRunLoopMode>)) {
        // SAFETY: the observer is valid, and the mode is a constant.
        let (source, mode) = unsafe { (self.0.run_loop_source(), kCFRunLoopCommonModes) };
        if let Some(main) = CFRunLoop::main() {
            f(&main, Some(&source), mode);
            main.wake_up();
        }
    }
}

impl Drop for TitleObserver {
    fn drop(&mut self) {
        self.on_main_loop(CFRunLoop::remove_source);
    }
}
