//! The bar on one monitor.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::{
    NSColor, NSDragOperation, NSDraggingInfo, NSEvent, NSEventPhase, NSFont, NSGlassEffectView,
    NSPanel, NSPasteboardTypeFileURL, NSTextAlignment, NSTrackingArea, NSTrackingAreaOptions,
    NSView, NSWindowOcclusionState, NSWorkspace,
};
use objc2_foundation::{NSArray, NSPoint, NSProcessInfo, NSRect, NSSize, NSURL};
use objc2_quartz_core::CALayer;

use super::icons::Picture;
use super::layers::{self, Layer};
use super::penguin::PenguinLayers;
use super::stats::{Sizes, StatsLayer};
use super::{Glass, draw, glass_panel, icons};
use crate::app::{self, MenuFor};
use crate::config::{Combine, Config};
use crate::geometry::Rect;
use crate::layout::{
    Buttons, Item, Kind, LABEL_GAP, Magnifier, PADDING, Row, SPACING, app_order, drop_index, mate,
    move_app, numbered, slice_frames, splits, text_room,
};
use crate::model::{DisplayId, Window};
use crate::pairs::DOTS;
use crate::penguin::{self, Surfer, Water};
use crate::places::{self, Fate};
use crate::platform::files;
use crate::stats::Figures;

pub struct Bar {
    pub display: DisplayId,
    pub view: Retained<BarView>,
    panel: Retained<NSPanel>,
}

impl Bar {
    pub fn new(mtm: MainThreadMarker, display: DisplayId, config: &Config) -> Self {
        let view = BarView::new(mtm, display, config);
        let (panel, glass) = glass_panel(mtm, &view, Glass::Bar);
        _ = view.ivars().glass.set(glass);
        view.configure(config);
        Self { display, view, panel }
    }

    /// Moves the bar, in AppKit screen coordinates, and makes sure it shows.
    pub fn place(&self, mut frame: NSRect) {
        let space = icons::color_space(self.panel.mtm());
        if self.panel.colorSpace().as_ref() != Some(&space) {
            self.panel.setColorSpace(Some(&space));
            self.view.refresh();
        }
        frame.size.height = self.view.wanted_height();
        if self.panel.frame() != frame {
            self.panel.setFrame_display(frame, true);
            self.view.refresh();
        }
        if !self.panel.isVisible() {
            self.panel.orderFrontRegardless();
        }
    }

    pub fn close(&self) {
        self.panel.close();
    }

    /// Whether any of it shows. It does not in front of a full-screen window, or
    /// while the screen is locked.
    pub fn is_seen(&self) -> bool {
        self.panel.occlusionState().contains(NSWindowOcclusionState::Visible)
    }
}

fn opacity(config: &Config) -> f64 {
    1.0 - config.transparency / 100.0
}

/// What the shelf is filled with.
fn background(config: &Config) -> Retained<NSColor> {
    config.color.map_or_else(NSColor::windowBackgroundColor, draw::color)
}

/// For marks on the shelf. Labels go with the system's appearance, so they may
/// not show on a color that hides most of the glass.
fn ink(config: &Config) -> Retained<NSColor> {
    match config.color {
        Some(color) if opacity(config) >= 0.5 => {
            if color.is_light() {
                NSColor::blackColor()
            } else {
                NSColor::whiteColor()
            }
        }
        _ => NSColor::labelColor(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Button(usize),
    Slice(u64),
    /// Between apps, minimized windows and folders.
    Separator,
    ShowDesktop,
    Background,
}

/// A live piece of a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliceView {
    pub id: u64,
    /// In points, as it looks in its window.
    pub size: (f64, f64),
    /// The window cannot be seen, so this is an old picture.
    pub stale: bool,
}

/// Everything that can be seen, from back to front.
struct BarLayers {
    root: Retained<CALayer>,
    /// Takes clicks between the shelf and the edges of the screen.
    below: Layer,
    shelf: Layer,
    inner: Layer,
    target: Layer,
    desktop: Layer,
    disk: Caption,
    stats: StatsLayer,
    separators: Vec<Layer>,
    slices: HashMap<u64, Layer>,
    buttons: HashMap<String, ButtonLayers>,
    penguin: PenguinLayers,
}

impl BarLayers {
    fn new(root: Retained<CALayer>) -> Self {
        Self {
            below: Layer::on(&root),
            shelf: Layer::on(&root),
            inner: Layer::on(&root),
            target: Layer::on(&root),
            desktop: Layer::on(&root),
            disk: Caption::new(&root),
            stats: StatsLayer::new(&root),
            separators: vec![],
            slices: HashMap::new(),
            buttons: HashMap::new(),
            penguin: PenguinLayers::new(&root),
            root,
        }
    }
}

struct ButtonLayers {
    back: Layer,
    plate: Layer,
    glow: Layer,
    icon: Layer,
    cobweb: Layer,
    disc: Layer,
    line: Layer,
    /// Have the colors of pairs of windows.
    dots: [Layer; DOTS],
    caption: Caption,
    badge: Layer,
    /// How many tabs and windows there are.
    count: Layer,
    /// The number key of the button.
    number: Layer,
}

/// Everything that decides how a label looks.
#[derive(PartialEq)]
struct Label {
    text: String,
    width: f64,
    font_size: f64,
    density: f64,
    /// Red, green, blue and alpha.
    color: [f64; 4],
}

impl ButtonLayers {
    fn new(root: &CALayer) -> Self {
        Self {
            back: Layer::on(root),
            plate: Layer::on(root),
            glow: Layer::on(root),
            icon: Layer::on(root),
            cobweb: Layer::on(root),
            disc: Layer::on(root),
            line: Layer::on(root),
            dots: std::array::from_fn(|_| Layer::on(root)),
            caption: Caption::new(root),
            badge: Layer::on(root),
            count: Layer::on(root),
            number: Layer::on(root),
        }
    }

    fn order(&self, z: f64) {
        for layer in [
            &self.back,
            &self.plate,
            &self.glow,
            &self.icon,
            &self.cobweb,
            &self.disc,
            &self.line,
            &self.caption.label,
            &self.badge,
            &self.count,
            &self.number,
        ] {
            layer.order(z);
        }
        self.dots.iter().for_each(|dot| dot.order(z));
    }
}

struct Drag {
    from: usize,
    /// Pointer position within the button when the drag started.
    grab: f64,
    x: f64,
}

/// An icon jumps a few times when something is done, and all the time while its
/// app is starting.
#[derive(Clone, Copy)]
struct Jump {
    since: Instant,
    launch: bool,
    /// After how many seconds it stops, if that is known.
    end: Option<f64>,
}

impl Jump {
    fn new(launch: bool) -> Self {
        Self { since: Instant::now(), launch, end: (!launch).then_some(JUMP_TIME) }
    }

    fn seconds(&self) -> f64 {
        self.since.elapsed().as_secs_f64()
    }

    fn is_over(&self) -> bool {
        self.end.is_some_and(|end| self.seconds() >= end)
    }

    /// Stops the next time the icon is down.
    fn land(&mut self) {
        self.end.get_or_insert((self.seconds() / BOUNCE_TIME).ceil() * BOUNCE_TIME);
    }

    /// From 0 to 1.
    fn height(&self) -> f64 {
        match self.seconds() {
            _ if self.is_over() => 0.0,
            s if self.launch => hop(s / BOUNCE_TIME),
            s => jump(s),
        }
    }
}

/// Animated state of a button, from 0 to 1.
#[derive(Clone, Copy, Default)]
struct Levels {
    hover: f64,
    active: f64,
}

pub struct Ivars {
    display: DisplayId,
    config: RefCell<Config>,
    /// Lies behind this view, and follows the shelf.
    glass: OnceCell<Retained<NSGlassEffectView>>,
    /// What the bar can show.
    buttons: RefCell<Buttons>,
    /// The ones that it shows.
    items: RefCell<Vec<Item>>,
    hover: Cell<Option<Hit>>,
    /// Where the pointer is, or was when it left.
    pointer: Cell<f64>,
    /// How far magnification has faded in, from 0 to 1.
    zoom: Cell<f64>,
    /// How much the panel has grown to make room above the shelf.
    room: Cell<f64>,
    pressed: Cell<Option<(Hit, f64)>>,
    drag: RefCell<Option<Drag>>,
    /// The pressed icon is outside of the bar, on its way to another monitor.
    carrying: Cell<bool>,
    /// The pressed icon has moved too far for a mere click.
    lifted: Cell<bool>,
    /// An icon from another monitor would land here.
    target: Cell<bool>,
    /// The button that a dragged icon would be paired with.
    mate: RefCell<Option<String>>,
    /// Icons that jump.
    jumps: RefCell<HashMap<String, Jump>>,
    /// The statistics, if this bar has them.
    figures: RefCell<Option<Figures>>,
    /// How large the statistics are at this height of the bar, once that is known.
    disk_width: Cell<Option<f64>>,
    stats_sizes: Cell<Option<Sizes>>,
    /// What the statistics take from the left end of the shelf. 0 if they do not show.
    lead: Cell<f64>,
    slices: RefCell<Vec<SliceView>>,
    pictures: RefCell<HashMap<u64, Picture>>,
    layers: RefCell<Option<BarLayers>>,
    /// Scrolling that did not make up a whole step yet.
    scrolled: Cell<f64>,
    levels: RefCell<HashMap<String, Levels>>,
    animating: Cell<bool>,
    /// The penguin and when he last moved, while icons are magnified.
    surfer: Cell<Option<(Surfer, Instant)>>,
    /// While the number keys show: the digits that work, as bits.
    numbers: Cell<Option<u16>>,
}

const DRAG_THRESHOLD: f64 = 6.0;
/// How far above the bar an icon can be dragged before it is carried away.
const LEASH: f64 = 16.0;
/// Trackpad scrolling, in points, for one step back in time.
const SCROLL_STEP: f64 = 40.0;
const FRAME_TIME: Duration = Duration::from_millis(16);
/// How much closer things get to where they belong with each frame.
const STEP: f64 = 0.3;

define_class!(
    // SAFETY: overrides keep NSView's contracts; no Drop impl.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MacStartBarView"]
    #[ivars = Ivars]
    pub struct BarView;

    impl BarView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        /// AppKit then calls `updateLayer` instead of having the view drawn.
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }

        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            self.update();
        }

        /// Another width may have room for other buttons.
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: the method of the superclass with the same signature.
            unsafe { msg_send![super(self), setFrameSize: size] }
            self.arrange();
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.point_at(Some(self.position(event)));
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            self.file_over(info)
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            self.file_over(info)
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _info: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            self.point_at(None);
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            self.drop_files(info)
        }

        /// The monitor has another resolution now.
        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            // Icons have a dark look, too.
            icons::clear();
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            if let Some(app) = app::controller() {
                app.update_titles();
            }
            self.point_at(Some(self.position(event)));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.point_at(None);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let p = self.position(event);
            self.ivars().pressed.set(self.hit(p).map(|hit| (hit, p.x)));
            self.refresh();
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.dragged(self.position(event));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.released(self.position(event));
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            self.scrolled(self.position(event), event);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            let p = self.position(event);
            let Some(hit) = self.hit(p) else { return };
            let Some(app) = app::controller() else { return };
            // Icons shrink back while the menu is open.
            self.point_at(None);
            let y = self.shelf_top();
            match hit {
                Hit::Button(i) => {
                    let item = self.ivars().items.borrow().get(i).cloned();
                    if let Some(item) = item {
                        let x = self.resting_frames()[i].center().0;
                        app.show_menu(self, MenuFor::Item(&item), x, y);
                    }
                }
                Hit::Slice(id) => app.show_menu(self, MenuFor::Slice(id), p.x, y),
                _ => app.show_menu(self, MenuFor::Bar, p.x, y),
            }
        }
    }
);

impl BarView {
    pub fn new(mtm: MainThreadMarker, display: DisplayId, config: &Config) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            display,
            config: RefCell::new(config.clone()),
            glass: OnceCell::new(),
            buttons: RefCell::default(),
            items: RefCell::default(),
            hover: Cell::new(None),
            pointer: Cell::new(0.0),
            zoom: Cell::new(0.0),
            room: Cell::new(0.0),
            pressed: Cell::new(None),
            drag: RefCell::new(None),
            carrying: Cell::new(false),
            lifted: Cell::new(false),
            target: Cell::new(false),
            mate: RefCell::default(),
            jumps: RefCell::default(),
            figures: RefCell::default(),
            disk_width: Cell::default(),
            stats_sizes: Cell::new(None),
            lead: Cell::new(0.0),
            slices: RefCell::default(),
            pictures: RefCell::default(),
            layers: RefCell::new(None),
            scrolled: Cell::new(0.0),
            levels: RefCell::default(),
            animating: Cell::new(false),
            surfer: Cell::new(None),
            numbers: Cell::new(None),
        });
        // SAFETY: NSView's designated initializer.
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        // SAFETY: the owner is the view itself, which removes the area when it
        // goes away.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways
                    | NSTrackingAreaOptions::InVisibleRect,
                Some(&this),
                None,
            )
        };
        this.addTrackingArea(&area);
        this.setWantsLayer(true);
        // SAFETY: a constant string.
        this.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
        this
    }

    /// The place under dragged files, the files, and what a drop would do.
    fn drop_target(
        &self,
        info: &ProtocolObject<dyn NSDraggingInfo>,
    ) -> Option<(Item, Vec<PathBuf>, Fate, NSDragOperation)> {
        let p = self.convertPoint_fromView(info.draggingLocation(), None);
        let Some(Hit::Button(i)) = self.hit(p) else { return None };
        let item = self.ivars().items.borrow().get(i)?.clone();
        if !matches!(item.kind, Kind::Folder | Kind::Trash { .. }) {
            return None;
        }
        // SAFETY: a constant string.
        let kind = unsafe { NSPasteboardTypeFileURL };
        let files: Vec<PathBuf> = info
            .draggingPasteboard()
            .pasteboardItems()?
            .iter()
            .filter_map(|i| {
                // Finder hands out numbers instead of paths.
                let url = NSURL::URLWithString(&*i.stringForType(kind)?)?.filePathURL()?;
                Some(url.path()?.to_string().into())
            })
            .collect();
        if files.is_empty() {
            return None;
        }
        // The first of these that the other app allows.
        let allowed = info.draggingSourceOperationMask();
        let first = |of: &[NSDragOperation]| of.iter().copied().find(|o| allowed.contains(*o));
        let trash = matches!(item.kind, Kind::Trash { .. });
        let moving = first(if trash {
            &[NSDragOperation::Delete, NSDragOperation::Move, NSDragOperation::Generic]
        } else {
            &[NSDragOperation::Move]
        });
        let copying = first(&[NSDragOperation::Copy]);
        let folder = item.path.as_deref().map(Path::new);
        let near = folder.is_some_and(|folder| files.iter().all(|f| files::same_volume(f, folder)));
        let how = places::on_drop(item.kind, moving.is_some(), copying.is_some(), near)?;
        let operation = if how == Fate::Copy { copying? } else { moving? };
        Some((item, files, how, operation))
    }

    /// Files are being dragged over the bar.
    fn file_over(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
        let target = self.drop_target(info);
        let p = self.convertPoint_fromView(info.draggingLocation(), None);
        self.point_at(target.is_some().then_some(p));
        target.map_or(NSDragOperation::None, |(.., operation)| operation)
    }

    /// The files were let go. Returns whether they were taken.
    fn drop_files(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
        let target = self.drop_target(info);
        self.point_at(None);
        let (Some((item, files, how, _)), Some(app)) = (target, app::controller()) else {
            return false;
        };
        app.dropped(&item, files, how);
        true
    }

    /// Where the menu of a button goes.
    pub fn menu_point(&self, id: &str) -> Option<(f64, f64)> {
        let i = self.ivars().items.borrow().iter().position(|i| i.id == id)?;
        Some((self.resting_frames().get(i)?.center().0, self.shelf_top()))
    }

    /// Has the icons shrink back, as if the pointer had left.
    pub fn calm(&self) {
        self.point_at(None);
    }

    pub fn display(&self) -> DisplayId {
        self.ivars().display
    }

    pub fn configure(&self, config: &Config) {
        // The sizes may be others now.
        icons::clear();
        self.ivars().config.replace(config.clone());
        self.ivars().disk_width.set(None);
        self.ivars().stats_sizes.set(None);
        self.arrange();
        self.refresh();
    }

    pub fn set_items(&self, buttons: Buttons) {
        self.ivars().buttons.replace(buttons);
        self.arrange();
    }

    /// The buttons that the bar shows.
    pub fn items(&self) -> Vec<Item> {
        self.ivars().items.borrow().clone()
    }

    /// The button of a number key, counting from 0 for "1".
    pub fn numbered(&self, place: usize) -> Option<Item> {
        let room = self.resting_frames().len();
        let items = self.ivars().items.borrow();
        numbered(&items, room).get(place).map(|i| items[*i].clone())
    }

    /// Shows the digits of the number keys that work, or none. They do not move
    /// anything.
    pub fn set_numbers(&self, numbers: Option<u16>) {
        if self.ivars().numbers.replace(numbers) != numbers {
            self.setNeedsDisplay(true);
        }
    }

    /// The digit to show on the button at `index`.
    fn digit_of(&self, index: usize) -> Option<usize> {
        let working = self.ivars().numbers.get().filter(|_| !self.is_dragging())?;
        let room = self.resting_frames().len();
        let place =
            numbered(&self.ivars().items.borrow(), room).iter().position(|i| *i == index)?;
        (working & (1 << place) != 0).then_some((place + 1) % 10)
    }

    /// Whether any button has its label next to it right now. The bar does not
    /// magnify then.
    pub fn shows_labels(&self) -> bool {
        let compact = self.compact_width();
        let frames = self.resting_frames();
        let items = self.ivars().items.borrow();
        items
            .iter()
            .zip(frames)
            .any(|(i, f)| i.label.is_some() && text_room(f.w, compact).is_some())
    }

    /// How much icons grow under the pointer on this bar. 1 is not at all.
    fn magnification(&self) -> f64 {
        let scale = self.ivars().config.borrow().magnification;
        if scale > 1.0 && self.shows_labels() { 1.0 } else { scale }
    }

    /// Shows the buttons that there is room for.
    fn arrange(&self) {
        let v = self.ivars();
        // A drag keeps its buttons until it ends.
        if v.drag.borrow().is_some() {
            return;
        }
        let combine = v.config.borrow().combine;
        self.make_lead(combine);
        let row = self.row();
        let items = v.buttons.borrow().choose(combine, &row).to_vec();
        if *v.items.borrow() == items {
            return;
        }
        // A press or drag refers to buttons by position.
        let moved = !v.items.borrow().iter().map(|i| &i.id).eq(items.iter().map(|i| &i.id));
        if moved {
            v.pressed.set(None);
        }
        v.levels.borrow_mut().retain(|id, _| items.iter().any(|i| i.id == *id));
        // Combining and splitting give a window another button.
        let was_done = |item: &Item| {
            let same = |old: &Item| {
                let shares = |w: &Window| old.windows.iter().any(|o| o.id == w.id);
                old.id == item.id || item.windows.iter().any(shares)
            };
            v.items.borrow().iter().any(|i| i.done && same(i))
        };
        let mut jumps = v.jumps.borrow_mut();
        jumps.retain(|id, j| items.iter().any(|i| i.id == *id && (i.done || j.launch)));
        for item in &items {
            if item.done && !was_done(item) {
                jumps.insert(item.id.clone(), Jump::new(false));
            } else if item.launching {
                jumps.entry(item.id.clone()).or_insert_with(|| Jump::new(true));
            } else if let Some(jump) = jumps.get_mut(&item.id).filter(|j| j.launch) {
                jump.land();
            }
        }
        drop(jumps);
        v.items.replace(items);
        if moved
            && v.hover.get().is_some()
            && let Some(window) = self.window()
        {
            // Another button may be under the pointer now.
            let p = self.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
            v.hover.set(self.hit(p));
        }
        self.refresh();
        self.animate();
    }

    /// Gives the statistics their place at the left end, if there is room for them.
    fn make_lead(&self, combine: Combine) {
        let v = self.ivars();
        let row = Row { lead: self.wanted_lead(), ..self.row() };
        let fits = v.buttons.borrow().leave_lead(combine, &row);
        let lead = if fits { row.lead } else { 0.0 };
        if v.lead.replace(lead) != lead {
            self.setNeedsDisplay(true);
        }
    }

    fn wanted_lead(&self) -> f64 {
        let v = self.ivars();
        if v.figures.borrow().is_none() {
            return 0.0;
        }
        end_margin(&v.config.borrow()) + self.stats_sizes().size().0
    }

    fn stats_sizes(&self) -> Sizes {
        let v = self.ivars();
        let sizes = v.stats_sizes.get().unwrap_or_else(|| Sizes::new(v.config.borrow().height));
        v.stats_sizes.set(Some(sizes));
        sizes
    }

    /// Shows new statistics, or none.
    pub fn set_figures(&self, figures: Option<&Figures>) {
        let v = self.ivars();
        if v.figures.borrow().as_ref() == figures {
            return;
        }
        let before = v.figures.replace(figures.cloned());
        if before.as_ref().map(|f| &f.disk) != figures.map(|f| &f.disk) {
            v.disk_width.set(None);
            self.arrange();
        }
        if v.lead.get() > 0.0 {
            self.setNeedsDisplay(true);
        }
    }

    /// The item with this id, and the space its button takes up while pointed at.
    /// The frame's height is measured from the bottom of the bar.
    pub fn button(&self, id: &str) -> Option<(Item, Rect)> {
        let v = self.ivars();
        let items = v.items.borrow();
        let i = items.iter().position(|i| i.id == id)?;
        let resting = self.resting_frames();
        let frame = if self.shows_labels() {
            *resting.get(i)?
        } else {
            self.magnifier().settled(&resting, i)?
        };
        // He should not hide behind the flyout.
        let penguin = if self.has_surfer() { self.penguin_size() * penguin::STANDING } else { 0.0 };
        let h = v.config.borrow().height + self.gap() + self.overhang() + penguin;
        Some((items[i].clone(), Rect { y: 0.0, h, ..frame }))
    }

    pub fn set_slices(&self, slices: Vec<SliceView>) {
        let v = self.ivars();
        v.pictures.borrow_mut().retain(|id, _| slices.iter().any(|s| s.id == *id));
        if v.slices.replace(slices) != *v.slices.borrow() {
            self.arrange();
            self.refresh();
        }
    }

    pub fn set_slice_image(&self, id: u64, image: &Picture) {
        let v = self.ivars();
        if v.slices.borrow().iter().any(|s| s.id == id) {
            v.pictures.borrow_mut().insert(id, image.clone());
            self.setNeedsDisplay(true);
        }
    }

    /// How large a slice appears, in pixels. `None` if it is not here, or if there
    /// is no room for it.
    pub fn slice_pixels(&self, id: u64) -> Option<(f64, f64)> {
        let (_, frame) = self.slice_frames().into_iter().find(|(s, _)| s.id == id)?;
        let scale = self.window().map_or(2.0, |w| w.backingScaleFactor());
        Some((frame.w * scale, frame.h * scale))
    }

    fn slice_frames(&self) -> Vec<(SliceView, Rect)> {
        let v = self.ivars();
        let slices = v.slices.borrow();
        if slices.is_empty() {
            return vec![];
        }
        let shelf = self.shelf();
        let icons = self.resting_frames();
        let scale = self.magnification();
        let left = icons.last().map_or(shelf.x + PADDING, |last| {
            last.right() + Magnifier::new(scale, shelf.w).overflow(last.w) + PADDING
        });
        let right = shelf.right() - end_margin(&v.config.borrow()) - self.disk_room();
        let sizes: Vec<(f64, f64)> = slices.iter().map(|s| s.size).collect();
        let frames = slice_frames(&sizes, left, right, shelf.h - 2.0 * SLICE_MARGIN);
        let top = shelf.y + SLICE_MARGIN;
        slices.iter().copied().zip(frames.into_iter().map(|f| Rect { y: f.y + top, ..f })).collect()
    }

    /// What labeled buttons leave free for the slices: their full size, but at
    /// most a third of the bar.
    fn slice_room(&self) -> f64 {
        let v = self.ivars();
        let sizes: Vec<(f64, f64)> = v.slices.borrow().iter().map(|s| s.size).collect();
        let config = v.config.borrow();
        let height = config.height - 2.0 * SLICE_MARGIN;
        let full = slice_frames(&sizes, 0.0, f64::from(u16::MAX), height);
        let Some((first, last)) = full.first().zip(full.last()) else { return 0.0 };
        let shelf = self.bounds().size.width - 2.0 * config.gap;
        (last.right() - first.x).min(shelf / 3.0) + end_margin(&config)
    }

    /// Marks the bar as the place where a carried icon would land.
    pub fn set_target(&self, target: bool) {
        if self.ivars().target.replace(target) != target {
            self.refresh();
        }
    }

    /// Marks the button that a dragged icon would be paired with.
    pub fn set_mate(&self, id: Option<&str>) {
        if self.ivars().mate.borrow().as_deref() != id {
            self.ivars().mate.replace(id.map(str::to_owned));
            self.setNeedsDisplay(true);
        }
    }

    /// The button of another app at a point in AppKit screen coordinates. `here`
    /// tells whether the dragged item is one of this bar.
    pub fn mate_at(&self, item: &Item, at: NSPoint, here: bool) -> Option<Item> {
        let v = self.ivars();
        let p = self.convertPoint_fromView(self.window()?.convertPointFromScreen(at), None);
        if p.y < self.shelf_top() || p.y > self.bounds().size.height {
            return None;
        }
        let frames = self.resting_frames();
        // As for moving apps, the middle of the dragged icon counts.
        let x = match v.drag.borrow().as_ref().filter(|_| here) {
            Some(drag) => p.x - drag.grab + frames.get(drag.from)?.w / 2.0,
            None => p.x,
        };
        let items = v.items.borrow();
        mate(&frames, &items, item, x, here).map(|i| items[i].clone())
    }

    fn position(&self, event: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }

    /// Between the shelf and the edges of the screen.
    fn gap(&self) -> f64 {
        self.ivars().config.borrow().gap
    }

    /// The top edge of the glass. Above it there are only magnified icons.
    fn shelf_top(&self) -> f64 {
        self.bounds().size.height - self.gap() - self.ivars().config.borrow().height
    }

    /// The rounded piece of glass that holds the buttons. Unlike the Dock, it
    /// spans the monitor.
    fn shelf(&self) -> Rect {
        let width = self.bounds().size.width - 2.0 * self.gap();
        Rect::new(self.gap(), self.shelf_top(), width, self.ivars().config.borrow().height)
    }

    /// Updates the view and puts the glass under it in place.
    fn refresh(&self) {
        self.setNeedsDisplay(true);
        let Some(glass) = self.ivars().glass.get() else { return };
        let opacity = opacity(&self.ivars().config.borrow());
        // Glass is computed anew whenever something behind it changes, also if the
        // shelf hides all of it.
        let hidden = opacity == 0.0 || opacity == 1.0;
        glass.setHidden(hidden);
        if hidden {
            return;
        }
        let shelf = self.shelf();
        // The parent view is not flipped.
        let y = self.bounds().size.height - shelf.bottom();
        glass.setFrame(draw::ns(Rect { y, ..shelf }));
        glass.setCornerRadius(corner_radius(&self.ivars().config.borrow()));
        glass.setAlphaValue(opacity);
    }

    /// How far magnified icons and their badges rise above the glass.
    fn overhang(&self) -> f64 {
        let v = self.ivars();
        let scale = self.magnification();
        if scale <= 1.0 {
            return 0.0;
        }
        let config = v.config.borrow();
        let button = Rect::new(0.0, 0.0, 999.0, config.height);
        let icon = icon_frame(button, config.icon_size, scale);
        (BADGE_RISE * scale - icon.y).max(0.0).ceil()
    }

    /// The gap below the shelf belongs to the panel, so that buttons also react
    /// at the very edge of the screen.
    pub fn wanted_height(&self) -> f64 {
        self.ivars().config.borrow().height + self.gap() + self.ivars().room.get()
    }

    fn magnifier(&self) -> Magnifier {
        let scale = self.magnification();
        let mut magnifier = Magnifier::new(scale, self.bounds().size.width - 2.0 * self.gap());
        magnifier.limits.0 += self.gap() + self.ivars().lead.get();
        magnifier.limits.1 += self.gap() - self.disk_room();
        if let Some((_, first)) = self.slice_frames().first() {
            magnifier.limits.1 = magnifier.limits.1.min(first.x - PADDING / 2.0);
        }
        magnifier
    }

    /// The width of a button that only has an icon.
    fn compact_width(&self) -> f64 {
        self.ivars().config.borrow().icon_size + SPACING
    }

    /// What the buttons have to fit into.
    fn row(&self) -> Row {
        let compact = self.compact_width();
        let reserve = self.slice_room() + self.disk_room();
        let config = self.ivars().config.borrow();
        let max_width = self.bounds().size.width - 2.0 * config.gap;
        Row {
            compact,
            max_width,
            lead: self.ivars().lead.get(),
            reserve,
            height: config.height,
            alignment: config.alignment,
        }
    }

    fn resting_frames(&self) -> Vec<Rect> {
        let row = self.row();
        let frames = row.frames(&self.ivars().items.borrow());
        let gap = self.gap();
        frames.into_iter().map(|f| Rect { x: f.x + gap, y: self.shelf_top(), ..f }).collect()
    }

    /// The icon of a button, which sits at its left end if a label follows.
    fn icon_in(&self, item: &Item, button: Rect, scale: f64) -> Rect {
        let compact = self.compact_width();
        let labeled = item.label.is_some() && text_room(button.w, compact).is_some();
        let button = if labeled { Rect { w: compact, ..button } } else { button };
        icon_frame(button, self.ivars().config.borrow().icon_size, scale)
    }

    /// The same with everything that moves or shrinks it.
    fn standing_icon(&self, item: &Item, button: Rect, scale: f64) -> Rect {
        let mut icon = self.icon_in(item, button, scale);
        icon.y -= self.jump(&item.id);
        if item.minimized { smaller(icon, MINIMIZED_SIZE) } else { icon }
    }

    /// The buttons as they look right now.
    fn frames(&self) -> Vec<Rect> {
        let v = self.ivars();
        let frames = self.resting_frames();
        if v.zoom.get() > 0.0 && !self.shows_labels() {
            self.magnifier().apply(&frames, v.pointer.get(), v.zoom.get())
        } else {
            frames
        }
    }

    /// `None` is the empty space above the shelf, beside icons that rise from it.
    fn hit(&self, p: NSPoint) -> Option<Hit> {
        let shelf = self.shelf();
        let frames = self.frames();
        let button = frames.iter().position(|f| p.x >= f.x && p.x < f.right());
        if p.y < shelf.y {
            let i = button?;
            let scale = frames[i].w / self.resting_frames()[i].w;
            let icon = self.icon_in(self.ivars().items.borrow().get(i)?, frames[i], scale);
            // The penguin is on the way from the icon to the flyout above it.
            let penguin = self.surfer_frame().is_some_and(|f| f.contains(p.x, p.y));
            return (penguin || icon.contains(p.x, p.y)).then_some(Hit::Button(i));
        }
        if p.x >= shelf.right() - PADDING {
            return Some(Hit::ShowDesktop);
        }
        if let Some(i) = button {
            return Some(Hit::Button(i));
        }
        if let (Some(first), Some(last)) = (frames.first(), frames.last())
            && (first.x..last.right()).contains(&p.x)
        {
            return Some(Hit::Separator);
        }
        let slice = self.slice_frames().into_iter().find(|(_, f)| p.x >= f.x && p.x < f.right());
        Some(slice.map_or(Hit::Background, |(s, _)| Hit::Slice(s.id)))
    }

    /// The pointer moved, or left.
    fn point_at(&self, p: Option<NSPoint>) {
        let v = self.ivars();
        if let Some(p) = p {
            v.pointer.set(p.x);
            if v.zoom.get() > 0.0 {
                self.setNeedsDisplay(true);
            }
        }
        self.set_hover(p.and_then(|p| self.hit(p)));
        if v.surfer.get().is_some() {
            // He may be asleep, with nothing else moving.
            self.animate();
        }
    }

    fn set_hover(&self, hover: Option<Hit>) {
        let v = self.ivars();
        if v.hover.replace(hover) == hover {
            return;
        }
        self.setNeedsDisplay(true);
        self.animate();
        let id = match hover {
            Some(Hit::Button(i)) => v.items.borrow().get(i).map(|i| i.id.clone()),
            _ => None,
        };
        if let Some(app) = app::controller() {
            app.hovered(v.display, id);
        }
    }

    fn scrolled(&self, p: NSPoint, event: &NSEvent) {
        let v = self.ivars();
        // The past should not fly by after the fingers have left the trackpad.
        let coasting = event.momentumPhase() != NSEventPhase::None;
        let empty = matches!(self.hit(p), Some(Hit::Background | Hit::Separator | Hit::Slice(_)));
        if coasting || !empty {
            return;
        }
        if event.phase() == NSEventPhase::Began {
            v.scrolled.set(0.0);
        }
        let (dx, dy) = (event.scrollingDeltaX(), event.scrollingDeltaY());
        let delta = if dx.abs() > dy.abs() { dx } else { dy };
        let steps = if event.hasPreciseScrollingDeltas() {
            let total = v.scrolled.get() + delta;
            let steps = (total / SCROLL_STEP).trunc();
            v.scrolled.set(total - steps * SCROLL_STEP);
            steps as isize
        } else {
            // One notch of a mouse wheel, however fast it was turned.
            delta.signum() as isize * isize::from(delta != 0.0)
        };
        if let Some(app) = app::controller().filter(|_| steps != 0) {
            app.scroll_time(v.display, steps);
        }
    }

    /// Where a point of this view is on the screen, in AppKit coordinates.
    fn on_screen(&self, p: NSPoint) -> NSPoint {
        let p = self.convertPoint_toView(p, None);
        self.window().map_or(p, |w| w.convertPointToScreen(p))
    }

    /// The jar at a point: its button and its number.
    fn jar_at(&self, p: NSPoint) -> Option<(Hit, u64)> {
        let hit = self.hit(p)?;
        let Hit::Button(i) = hit else { return None };
        match self.ivars().items.borrow().get(i)?.kind {
            Kind::Jar { id, .. } => Some((hit, id)),
            _ => None,
        }
    }

    /// Whether a point is on the bar, or not far enough from it to leave it.
    fn is_near(&self, p: NSPoint) -> bool {
        let size = self.bounds().size;
        Rect::new(0.0, self.shelf_top() - LEASH, size.width, size.height + LEASH).contains(p.x, p.y)
    }

    /// Whether a pressed icon follows the pointer along the bar without being able
    /// to stay there. The others can be put in another order.
    fn is_loose(&self, item: &Item, p: NSPoint) -> bool {
        let v = self.ivars();
        let Some((Hit::Button(from), _)) = v.pressed.get() else { return false };
        let home = self.resting_frames().get(from).is_some_and(|f| p.x >= f.x && p.x < f.right());
        v.lifted.get()
            && !home
            && !item.movable()
            && app::controller().is_some_and(|app| app.can_pair(item))
    }

    /// Hands the icon to the controller while it is outside of the bar, or over a
    /// jar or another app. Returns whether it is.
    fn carry(&self, item: &Item, p: NSPoint) -> bool {
        let v = self.ivars();
        let Some(app) = app::controller() else { return false };
        let at = self.on_screen(p);
        let jar = self.jar_at(p).filter(|_| !item.windows.is_empty());
        let mate = app.mate_at(v.display, item, at).filter(|_| v.lifted.get() && jar.is_none());
        let away = jar.is_some()
            || mate.is_some()
            || self.is_loose(item, p)
            || (!self.is_near(p) && app.can_carry(item));
        if away {
            app.carry(v.display, item, at, mate.as_ref());
        } else if v.carrying.get() {
            app.stop_carrying();
        }
        if v.carrying.replace(away) != away {
            self.set_hover(None);
            self.refresh();
            self.animate();
        }
        if away {
            self.set_hover(jar.map(|(hit, _)| hit));
        }
        away
    }

    fn dragged(&self, p: NSPoint) {
        let v = self.ivars();
        let x = p.x;
        let Some((Hit::Button(from), start)) = v.pressed.get() else { return };
        if !v.lifted.get() && ((x - start).abs() >= DRAG_THRESHOLD || p.y < self.shelf_top()) {
            v.lifted.set(true);
            self.animate();
        }
        let item = v.items.borrow().get(from).cloned();
        if item.is_some_and(|item| self.carry(&item, p)) {
            return;
        }
        let frames = self.resting_frames();
        let Some(frame) = frames.get(from).copied() else { return };
        if v.drag.borrow().is_none() {
            let movable = v.items.borrow().get(from).is_some_and(Item::movable);
            if !movable || (x - start).abs() < DRAG_THRESHOLD {
                return;
            }
            v.drag.replace(Some(Drag { from, grab: (start - frame.x).clamp(0.0, frame.w), x }));
            if let Some(app) = app::controller() {
                app.close_flyout();
            }
        }
        if let Some(drag) = v.drag.borrow_mut().as_mut() {
            drag.x = x;
            let center = x - drag.grab + frame.w / 2.0;
            let to = drop_index(&frames, &v.items.borrow(), drag.from, center);
            if to != drag.from {
                move_app(&mut v.items.borrow_mut(), drag.from, to);
                drag.from = to;
                v.pressed.set(Some((Hit::Button(to), start)));
            }
        }
        self.refresh();
        self.animate();
    }

    fn released(&self, p: NSPoint) {
        let v = self.ivars();
        let item = match v.pressed.get() {
            Some((Hit::Button(i), _)) => v.items.borrow().get(i).cloned(),
            _ => None,
        };
        // Depends on the drag that ends here.
        let mate = item
            .as_ref()
            .filter(|_| v.carrying.get())
            .and_then(|item| app::controller()?.mate_at(v.display, item, self.on_screen(p)));
        let key = item.as_ref().map(|item| item.key.clone()).unwrap_or_default();
        let pressed = v.pressed.take();
        let dragged = v.drag.take().is_some();
        let carried = v.carrying.take();
        v.lifted.set(false);
        self.refresh();
        let Some(app) = app::controller() else { return };
        if carried {
            let landed = match item {
                Some(item) if let Some((_, jar)) = self.jar_at(p) => {
                    app.stop_carrying();
                    app.fill_jar(jar, &item.windows);
                    true
                }
                Some(item) if let Some((display, mate)) = mate => {
                    app.stop_carrying();
                    app.pair_items(&item, display, &mate);
                    true
                }
                // Only an icon that has left the bar can be thrown.
                Some(_) if self.is_near(p) => {
                    app.stop_carrying();
                    false
                }
                Some(item) => app.drop_carried(v.display, &item, self.on_screen(p)),
                None => {
                    app.stop_carrying();
                    false
                }
            };
            if landed || !dragged {
                // Apps that were pushed aside on the way go back.
                app.update_items();
                self.point_at(Some(p));
                self.animate();
                return;
            }
        }
        if dragged {
            let order = app_order(&v.items.borrow());
            app.reorder_apps(&order, &key);
            self.point_at(Some(p));
            self.animate();
            return;
        }
        let Some(hit) = self.hit(p).filter(|hit| pressed.is_some_and(|(p, _)| p == *hit)) else {
            return;
        };
        match hit {
            Hit::Button(i) => {
                let item = v.items.borrow().get(i).cloned();
                if let Some(item) = item {
                    if item.kind == Kind::App {
                        self.celebrate();
                    }
                    app.clicked(v.display, &item);
                }
            }
            Hit::Slice(id) => app.slice_clicked(id),
            Hit::ShowDesktop => app.show_desktop(),
            Hit::Separator | Hit::Background => {}
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.ivars().drag.borrow().is_some() || self.ivars().carrying.get()
    }

    /// Moves every button one step towards its resting look, and schedules the
    /// next step until all of them are there.
    fn animate(&self) {
        let v = self.ivars();
        if v.animating.get() {
            return;
        }
        let instant = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        // In Low Power Mode it takes half as many frames for the same time.
        let sparing = NSProcessInfo::processInfo().isLowPowerModeEnabled();
        let (time, share) = if sparing {
            (2 * FRAME_TIME, 1.0 - (1.0 - STEP) * (1.0 - STEP))
        } else {
            (FRAME_TIME, STEP)
        };
        let mut moving = false;
        let mut step = |value: &mut f64, target: f64| {
            *value += (target - *value) * share;
            if instant || (target - *value).abs() < 0.02 {
                *value = target;
            } else {
                moving = true;
            }
        };
        let pointed_at = matches!(v.hover.get(), Some(Hit::Button(_) | Hit::Separator));
        let still = !self.is_dragging() && !v.lifted.get();
        let magnify = self.magnification() > 1.0 && pointed_at && still;
        let mut zoom = v.zoom.get();
        step(&mut zoom, if magnify { 1.0 } else { 0.0 });
        v.zoom.set(zoom);
        for (i, item) in v.items.borrow().iter().enumerate() {
            let hovered = v.hover.get() == Some(Hit::Button(i));
            let mut levels = v.levels.borrow_mut();
            let level = levels.entry(item.id.clone()).or_default();
            step(&mut level.hover, if hovered { 1.0 } else { 0.0 });
            step(&mut level.active, active_target(item));
        }
        let mut jumps = v.jumps.borrow_mut();
        jumps.retain(|_, jump| !instant && !jump.is_over());
        let jumping = !jumps.is_empty();
        drop(jumps);
        let magnified = if zoom > 0.0 { self.headroom() } else { 0.0 };
        self.make_room(if jumping { magnified.max(self.jump_height()) } else { magnified });
        let surfing = self.surf();
        if moving || jumping || surfing {
            v.animating.set(true);
            let display = v.display;
            let next = DispatchTime::try_from(time).unwrap_or(DispatchTime::NOW);
            _ = DispatchQueue::main().after(next, move || {
                if let Some(view) = app::controller().and_then(|a| a.view(display)) {
                    view.ivars().animating.set(false);
                    view.setNeedsDisplay(true);
                    view.animate();
                }
            });
        }
    }

    /// Whether the penguin comes when icons are magnified. He never stands still
    /// for long, so he stays away if the user wants less motion.
    fn has_surfer(&self) -> bool {
        self.ivars().config.borrow().penguin
            && self.magnification() > 1.0
            && !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }

    /// The sides of the square that the penguin stands in: as large as the icon
    /// below him.
    fn penguin_size(&self) -> f64 {
        (self.ivars().config.borrow().icon_size * self.magnification()).round()
    }

    /// How much room magnified icons and the penguin need above the shelf.
    fn headroom(&self) -> f64 {
        let penguin = if self.has_surfer() { self.penguin_size() * penguin::HEADROOM } else { 0.0 };
        self.overhang() + penguin.ceil()
    }

    /// Moves the penguin along. Returns whether he keeps moving.
    fn surf(&self) -> bool {
        // The main thread may have been busy.
        const LONGEST: f64 = 0.05;
        let v = self.ivars();
        let icons = self.standing_icons();
        let middle = |icon: &Rect| icon.center().0;
        let pointer = v.pointer.get();
        let near = |x: f64| (x - pointer).abs();
        let perch = icons.iter().map(middle).min_by(|a, b| near(*a).total_cmp(&near(*b)));
        let Some(perch) = perch.filter(|_| v.zoom.get() > 0.0 && self.has_surfer()) else {
            v.surfer.set(None);
            return false;
        };
        // Beside the row there is no wave.
        let pointer = pointer.clamp(middle(&icons[0]), middle(&icons[icons.len() - 1]));
        let now = Instant::now();
        let (mut surfer, before) = v.surfer.get().unwrap_or((Surfer::new(pointer), now));
        let seconds = (now - before).as_secs_f64().min(LONGEST);
        let moving = surfer.pass(seconds, pointer, perch, self.compact_width());
        v.surfer.set(Some((surfer, now)));
        moving
    }

    /// The penguin is happy about a click.
    fn celebrate(&self) {
        let v = self.ivars();
        if let Some((mut surfer, since)) = v.surfer.get() {
            surfer.celebrate();
            v.surfer.set(Some((surfer, since)));
            self.animate();
        }
    }

    /// The icons as they look right now, without the empty space above them.
    fn standing_icons(&self) -> Vec<Rect> {
        let (resting, frames) = (self.resting_frames(), self.frames());
        let items = self.ivars().items.borrow();
        let icons = items.iter().zip(resting.iter().zip(&frames));
        icons
            .map(|(item, (rest, frame))| self.standing_icon(item, *frame, frame.w / rest.w))
            .map(|icon| icon.inset(0.0, ICON_EDGE * icon.h))
            .collect()
    }

    /// The water that the penguin surfs on.
    fn water(&self, surfer: &Surfer) -> Option<Water> {
        Water::new(&self.standing_icons(), self.penguin_size(), surfer)
    }

    /// The square that the penguin stands in, and how the wave tilts him.
    fn surfer_place(&self, surfer: &Surfer, water: &Water) -> (Rect, f64) {
        let size = self.penguin_size();
        // The board is a bit in the water.
        let y = water.surface(surfer.x) - size * (0.96 + surfer.look().lift);
        let frame = Rect::new(surfer.x - size / 2.0, y.max(0.0), size, size);
        (frame, water.slope(surfer.x, size / 2.0))
    }

    fn surfer_frame(&self) -> Option<Rect> {
        let (surfer, _) = self.ivars().surfer.get()?;
        Some(self.surfer_place(&surfer, &self.water(&surfer)?).0)
    }

    /// Shows the penguin at some moment, for rendering without a run loop.
    pub fn show_surfer(&self, surfer: Surfer) {
        self.ivars().surfer.set(Some((surfer, Instant::now())));
    }

    fn jump_height(&self) -> f64 {
        (self.ivars().config.borrow().icon_size * 0.6).round()
    }

    /// How far above its place an icon is.
    fn jump(&self, id: &str) -> f64 {
        let jump = self.ivars().jumps.borrow().get(id).copied();
        jump.map_or(0.0, |jump| jump.height() * self.jump_height())
    }

    /// Grows the panel upwards while icons are magnified or jump. The rest of the
    /// time it must not cover, and take clicks from, the windows above the bar.
    fn make_room(&self, room: f64) {
        if self.ivars().room.replace(room) == room {
            return;
        }
        if let Some(window) = self.window() {
            let mut frame = window.frame();
            frame.size = NSSize::new(frame.size.width, self.wanted_height());
            window.setFrame_display(frame, true);
        }
    }

    /// Skips animations, for rendering without a run loop. With a pointer
    /// position, icons are magnified around it.
    pub fn settle(&self, pointer: Option<f64>) {
        let v = self.ivars();
        v.pointer.set(pointer.unwrap_or(0.0));
        v.zoom.set(if pointer.is_some() { 1.0 } else { 0.0 });
        v.room.set(if pointer.is_some() { self.headroom() } else { 0.0 });
        let surfer = pointer.filter(|_| self.has_surfer()).map(Surfer::new);
        v.surfer.set(surfer.map(|surfer| (surfer, Instant::now())));
        let resting = |i: &Item| (i.id.clone(), Levels { hover: 0.0, active: active_target(i) });
        let levels = v.items.borrow().iter().map(resting).collect();
        v.levels.replace(levels);
    }

    /// Brings the layers up to date with everything that is known.
    fn update(&self) {
        let v = self.ivars();
        let Some(root) = self.layer() else { return };
        let density = self.window().map_or(2.0, |w| w.backingScaleFactor());
        layers::at_once(|| {
            let mut layers = v.layers.borrow_mut();
            let layers = layers.get_or_insert_with(|| BarLayers::new(root));
            self.update_shelf(layers);
            self.update_stats(layers, density);
            self.update_slices(layers);

            let items = v.items.borrow();
            layers.buttons.retain(|id, _| items.iter().any(|i| i.id == *id));
            let drag = v.drag.borrow();
            // While the icon is carried, its place in the bar stays visible.
            let drag = drag.as_ref().filter(|_| !v.carrying.get());
            let resting = self.resting_frames();
            let frames = self.frames();
            self.update_separators(layers, &splits(&items), &frames);
            let surfer = v.surfer.get().filter(|_| self.has_surfer()).map(|(surfer, _)| surfer);
            match surfer.and_then(|surfer| Some((surfer, self.water(&surfer)?))) {
                Some((surfer, water)) => {
                    let (frame, slope) = self.surfer_place(&surfer, &water);
                    let zoom = v.zoom.get();
                    layers.penguin.show_water(&water, zoom, density);
                    layers.penguin.show(&surfer.look(), frame, slope, zoom, density);
                }
                None => layers.penguin.hide(),
            }
            for (i, item) in items.iter().enumerate() {
                let (Some(rest), Some(frame)) = (resting.get(i), frames.get(i)) else {
                    // There is no room for it.
                    layers.buttons.remove(&item.id);
                    continue;
                };
                let root = &layers.root;
                let button = layers.buttons.entry(item.id.clone());
                let button = button.or_insert_with(|| ButtonLayers::new(root));
                match drag.filter(|d| d.from == i) {
                    Some(d) => {
                        button.order(2.0);
                        let frame = Rect { x: d.x - d.grab, ..*rest };
                        self.update_button(button, i, item, frame, 1.0, density);
                    }
                    None => {
                        button.order(1.0);
                        let scale = frame.w / rest.w;
                        self.update_button(button, i, item, *frame, scale, density);
                    }
                }
            }
        });
    }

    fn update_shelf(&self, layers: &BarLayers) {
        let v = self.ivars();
        let shelf = self.shelf();
        let config = v.config.borrow();
        let radius = corner_radius(&config);
        // The glass alone never gets solid, so a plain color fades in with it.
        // Clicks fall through wherever nothing at all is shown. That must not
        // happen on the shelf, nor between it and the edges of the screen.
        let backing = |alpha| background(&config).colorWithAlphaComponent(alpha);
        let width = self.bounds().size.width;
        let below = Rect::new(0.0, shelf.center().1, width, shelf.h / 2.0 + self.gap());
        layers.below.fill(below, 0.0, &backing(BARELY));
        layers.shelf.fill(shelf, radius, &backing(opacity(&config).max(BARELY)));
        let line = config.outline_opacity / 100.0;
        if let Some(color) = config.outline_color {
            layers.shelf.outline(shelf, radius, &draw::color(color).colorWithAlphaComponent(line));
            layers.inner.hide();
        } else {
            // A dark and a light line, so that the shape shows on any background.
            let dark = NSColor::blackColor().colorWithAlphaComponent(line * 0.5);
            layers.shelf.outline(shelf, radius, &dark);
            let light = NSColor::whiteColor().colorWithAlphaComponent(line);
            layers.inner.outline(shelf.inset(1.0, 1.0), (radius - 1.0).max(0.0), &light);
        }
        if v.target.get() {
            let accent = NSColor::controlAccentColor();
            layers.target.fill(shelf, radius, &accent.colorWithAlphaComponent(0.25));
            layers.target.outline(shelf, radius, &accent);
        } else {
            layers.target.hide();
        }
        if v.hover.get() == Some(Hit::ShowDesktop) {
            let (x, y) = (shelf.right() - PADDING / 2.0 - 1.0, shelf.center().1 - 8.0);
            let color = ink(&config).colorWithAlphaComponent(0.5);
            layers.desktop.fill(Rect::new(x, y, 1.0, 16.0), 0.0, &color);
        } else {
            layers.desktop.hide();
        }
    }

    fn disk_room(&self) -> f64 {
        let v = self.ivars();
        let figures = v.figures.borrow();
        let Some(f) = figures.as_ref().filter(|f| !f.disk.is_empty()) else { return 0.0 };
        let config = v.config.borrow();
        let width = v.disk_width.get().unwrap_or_else(|| {
            let font = NSFont::systemFontOfSize((config.height / 4.0).clamp(11.0, 14.0).round());
            draw::text_size(&f.disk, &font).0.ceil() + PADDING + end_margin(&config)
        });
        v.disk_width.set(Some(width));
        width.min(self.bounds().size.width / 3.0)
    }

    fn update_stats(&self, layers: &BarLayers, density: f64) {
        let v = self.ivars();
        let figures = v.figures.borrow();
        let Some(figures) = figures.as_ref().filter(|_| v.lead.get() > 0.0) else {
            layers.disk.label.hide();
            layers.stats.hide();
            return;
        };
        let (shelf, config) = (self.shelf(), v.config.borrow());
        let place = (shelf.x + end_margin(&config), shelf.center().1);
        let x = shelf.right() - self.disk_room() + PADDING;
        let width = shelf.right() - end_margin(&config) - x;
        if width > 0.0
            && self.resting_frames().last().is_none_or(|last| last.right() + PADDING <= x)
        {
            update_label(&layers.disk, &config, &figures.disk, (x, width), place.1, density);
        } else {
            layers.disk.label.hide();
        }
        layers.stats.show(figures, self.stats_sizes(), place, &ink(&config), density);
    }

    fn update_separators(&self, layers: &mut BarLayers, splits: &[usize], frames: &[Rect]) {
        let shelf = self.shelf();
        let color = ink(&self.ivars().config.borrow()).colorWithAlphaComponent(0.35);
        layers.separators.resize_with(splits.len(), || Layer::on(&layers.root));
        for (split, layer) in splits.iter().zip(&layers.separators) {
            let (Some(left), Some(right)) = (frames.get(split - 1), frames.get(*split)) else {
                // There is no room for the buttons behind it.
                layer.hide();
                continue;
            };
            let (x, h) = (f64::midpoint(left.right(), right.x), (shelf.h * 0.55).round());
            layer.fill(Rect::new(x - 0.5, shelf.center().1 - h / 2.0, 1.0, h), 0.0, &color);
        }
    }

    fn update_slices(&self, layers: &mut BarLayers) {
        let v = self.ivars();
        let pictures = v.pictures.borrow();
        let frames = self.slice_frames();
        layers.slices.retain(|id, _| frames.iter().any(|(s, _)| s.id == *id));
        for (slice, frame) in frames {
            let layer = layers.slices.entry(slice.id).or_insert_with(|| Layer::on(&layers.root));
            let hovered = v.hover.get() == Some(Hit::Slice(slice.id));
            let edge =
                if hovered { NSColor::controlAccentColor() } else { ink(&v.config.borrow()) };
            let edge = edge.colorWithAlphaComponent(if hovered { 1.0 } else { 0.25 });
            layer.outline(frame, 4.0, &edge);
            layer.opacity(if slice.stale { 0.35 } else { 1.0 });
            if let Some(picture) = pictures.get(&slice.id) {
                layer.picture(frame, picture);
            }
        }
    }

    fn update_button(
        &self,
        layers: &ButtonLayers,
        index: usize,
        item: &Item,
        frame: Rect,
        scale: f64,
        density: f64,
    ) {
        let v = self.ivars();
        let magnification = self.magnification();
        let config = v.config.borrow();
        let level = v.levels.borrow().get(&item.id).copied().unwrap_or_default();
        let plate = frame.inset(2.0, 4.0);
        // The plate would look odd behind an icon that has outgrown it.
        let fade = 1.0 - (scale - 1.0) / (magnification - 1.0).max(0.01);
        let strength = (0.07 * level.hover + 0.10 * level.active) * fade.clamp(0.0, 1.0);
        if strength > 0.0 {
            let label = ink(&config);
            layers.plate.fill(plate, 5.0, &label.colorWithAlphaComponent(strength));
            // A second plate peeks out behind apps with several windows.
            if item.windows.len() > 1 {
                let back = Rect { x: plate.x + 3.0, ..plate };
                layers.back.fill(back, 5.0, &label.colorWithAlphaComponent(strength * 0.6));
            } else {
                layers.back.hide();
            }
        } else {
            layers.plate.hide();
            layers.back.hide();
        }

        if v.mate.borrow().as_ref() == Some(&item.id) {
            let accent = NSColor::controlAccentColor();
            layers.plate.fill(plate, 5.0, &accent.colorWithAlphaComponent(0.6));
        }

        let pressed = v.pressed.get().map(|p| p.0) == Some(Hit::Button(index));
        // One set of bitmaps for icons at rest, and a larger one for all that move.
        let moving = scale > 1.0 || pressed;
        let largest = if moving { magnification } else { 1.0 };
        let icon = self.standing_icon(item, frame, scale);
        let shrink = if pressed { icon.w * 0.07 } else { 0.0 };
        // Pointing at a dusty icon wipes it clean for the moment.
        let dust = if item.done { 0.0 } else { item.dust * (1.0 - level.hover) };
        let alpha = if pressed && v.carrying.get() { 0.3 } else { 1.0 - MOST_FADED * dust };
        let alpha = if item.minimized && !item.done {
            alpha.min(MINIMIZED_OPACITY + (1.0 - MINIMIZED_OPACITY) * level.hover)
        } else {
            alpha
        };
        let motion = !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        // It should not jump then, but still look busy.
        let alpha = if item.launching && !motion { alpha * 0.5 } else { alpha };
        let normal = icon.w / scale;
        let picture = match item.kind {
            Kind::Jar { open, .. } => icons::jar(&item.contents, open, normal * largest, density),
            _ => icons::picture(icon_of(item), normal * largest, density),
        };
        if let Some(picture) = picture {
            layers.icon.picture(icon.inset(shrink, shrink), &picture);
            layers.icon.opacity(alpha);
        }

        // A layer around or on the icon, whose size is given for a normal icon.
        let decorate = |layer: &Layer, name: &str, frame: Rect, opacity: f64, draw: fn(Rect)| {
            let size = frame.w / scale;
            let name = format!("{name} {size:.1} {largest}");
            match icons::stamp(name, density * largest, || (size, size), draw) {
                Some((picture, _)) if opacity > 0.0 => {
                    layer.picture(frame, &picture);
                    layer.opacity(opacity);
                }
                _ => layer.hide(),
            }
        };
        if item.heat > 0.0 {
            let glow = icon.inset(-0.32 * icon.w, -0.32 * icon.h);
            decorate(&layers.glow, "glow", glow, 0.25 + 0.75 * item.heat, icons::draw_glow);
        } else {
            layers.glow.hide();
        }
        // They come when the icon has nearly faded, and go like the dust.
        let webs =
            if config.cobwebs && !item.extra { ((dust - 0.7) / 0.3).clamp(0.0, 1.0) } else { 0.0 };
        if webs > 0.0 {
            let (x, y) = (icon.x + icon.w * 0.09, icon.y + icon.h * 0.09);
            let web = Rect::new(x, y, icon.w * 0.62, icon.h * 0.62);
            decorate(&layers.cobweb, "cobweb", web, webs, icons::draw_cobweb);
        } else {
            layers.cobweb.hide();
        }

        let mark = if item.done {
            Some(("checkmark", NSColor::systemGreenColor()))
        } else if item.watched {
            Some(("eye.fill", NSColor::systemIndigoColor()))
        } else if item.minimized {
            // Like the button that minimizes a window.
            Some(("minus", NSColor::systemOrangeColor()))
        } else {
            None
        };
        if let Some((name, color)) = mark {
            // A minimized icon is small, and its mark has to be readable anyway.
            let size =
                if name == "minus" { (normal * 0.5).max(15.0) } else { (normal * 0.42).max(12.0) };
            let disc = icons::stamp(
                format!("{name} {size} {largest}"),
                density * largest,
                || (size, size),
                |all| match name {
                    "minus" => draw::minus(all, &color),
                    _ => draw::symbol(name, all, &color),
                },
            );
            if let Some((picture, _)) = disc {
                let size = size * scale;
                let (x, y) = (icon.right() - size * 0.8, icon.bottom() - size * 0.9);
                layers.disc.picture(Rect::new(x, y, size, size), &picture);
            }
        } else {
            layers.disc.hide();
        }

        if level.active > 0.0 {
            let w = LINE * level.active;
            let line = Rect::new(plate.center().0 - w / 2.0, plate.bottom() - 3.0, w, 3.0);
            layers.line.fill(line, 1.5, &NSColor::controlAccentColor());
        } else {
            layers.line.hide();
        }
        for (i, dot) in layers.dots.iter().enumerate() {
            if let Some(color) = item.dots.get(i) {
                let place = dot_place(plate, level.active, i, item.dots.len());
                dot.fill(place, DOT / 2.0, &draw::pair_color(*color));
            } else {
                dot.hide();
            }
        }

        let room = text_room(frame.w, self.compact_width());
        if let (Some(text), Some(width)) = (&item.label, room) {
            // Level with the icon at rest, also while that jumps.
            let rest = self.icon_in(item, frame, 1.0);
            let x = rest.right() + LABEL_GAP;
            let paler = if item.minimized && !item.done {
                MINIMIZED_OPACITY + (1.0 - MINIMIZED_OPACITY) * level.hover
            } else {
                1.0
            };
            let carried = pressed && v.carrying.get();
            layers.caption.label.opacity(if carried { 0.3 } else { paler });
            update_label(&layers.caption, &config, text, (x, width), rest.center().1, density);
        } else {
            layers.caption.label.hide();
        }

        let pill = |kind: &str, text: &str, draw_back: fn(Rect)| {
            let font = NSFont::boldSystemFontOfSize(9.0);
            let height = PILL_HEIGHT;
            let widest = (frame.w / scale - 8.0).max(height);
            icons::stamp(
                format!("{kind} {text} {largest}"),
                density * largest,
                || ((draw::text_size(text, &font).0 + 7.0).clamp(height, widest), height),
                |all| {
                    draw_back(all);
                    draw::text(text, all, &font, &NSColor::whiteColor(), NSTextAlignment::Center);
                },
            )
        };
        let count = item.count().filter(|_| config.counts);
        if let Some((picture, (w, h))) =
            count.and_then(|n| pill("count", &n.to_string(), draw_count))
        {
            let place = count_place(icon, plate.x, (w * scale, h * scale), scale);
            layers.count.picture(place, &picture);
        } else {
            layers.count.hide();
        }

        let badge = item.badge.as_ref().and_then(|badge| {
            pill("badge", badge, |all| draw::fill(all, all.h / 2.0, &NSColor::systemRedColor()))
        });
        let badge = badge.map(|(picture, (w, h))| {
            let (w, h) = (w * scale, h * scale);
            let x = (icon.right() + 4.0 * scale - w).min(plate.right() - w);
            (picture, Rect::new(x, icon.y - BADGE_RISE * scale, w, h))
        });
        if let Some((picture, place)) = &badge {
            layers.badge.picture(*place, picture);
        } else {
            layers.badge.hide();
        }

        if let Some(digit) = self.digit_of(index) {
            let side = (config.icon_size / 2.0).clamp(14.0, 18.0).round();
            let plate = icons::stamp(
                format!("number {digit} {side} {largest} {density}"),
                density * largest,
                || (side, side),
                |all| draw_number(digit, all),
            );
            if let Some((picture, (side, _))) = plate {
                let badge = badge.map(|(_, place)| place);
                let place = number_place(icon, frame.x, side * scale, scale, badge);
                layers.number.picture(place, &picture);
            }
        } else {
            layers.number.hide();
        }
    }
}

/// The width of the line that marks the active app.
const LINE: f64 = 16.0;
/// The size of the dot that marks paired windows.
const DOT: f64 = 5.0;

/// Where one of the dots goes: next to each other below the icon, or on the right
/// of the line of the active app.
fn dot_place(plate: Rect, active: f64, index: usize, count: usize) -> Rect {
    let before = index as f64 - (count - 1) as f64 / 2.0 * (1.0 - active);
    let x = plate.center().0 + active * (LINE + DOT + 3.0) / 2.0 + before * (DOT + 2.0);
    Rect::new(x - DOT / 2.0, plate.bottom() - 1.5 - DOT / 2.0, DOT, DOT)
}

/// Where the count goes: at the lower left corner of the icon, away from the
/// badge, the number key and the marks at the other corners.
fn count_place(icon: Rect, edge: f64, (w, h): (f64, f64), scale: f64) -> Rect {
    Rect::new((icon.x - 4.0 * scale).max(edge), icon.bottom() - h * 0.8, w, h)
}

/// Gray, as a count does not ask for attention like a badge.
fn draw_count(all: Rect) {
    let radius = all.h / 2.0;
    draw::fill(all, radius, &NSColor::colorWithWhite_alpha(0.28, 0.95));
    draw::outline(all, radius, &NSColor::whiteColor().colorWithAlphaComponent(0.35));
}

/// Where the plate of a number key goes: at the upper left corner of the icon,
/// as high as the badge. A wide badge on a small icon reaches that far, so the
/// plate then makes way to the left, up to the edge of the button, or else goes
/// below the badge.
fn number_place(icon: Rect, edge: f64, side: f64, scale: f64, badge: Option<Rect>) -> Rect {
    // The rounded corners may touch.
    let slack = 1.5 * scale;
    let x = (icon.x - side * 0.4).max(edge);
    let place = Rect::new(x, icon.y - BADGE_RISE * scale, side, side);
    match badge {
        Some(badge) if badge.x + slack < place.right() => {
            let x = (badge.x + slack - side).min(x).max(edge);
            let y = if badge.x + slack < x + side { badge.bottom() } else { place.y };
            Rect { x, y, ..place }
        }
        _ => place,
    }
}

/// A dark plate with a light edge and a white digit, which shows on any icon and
/// in both appearances.
fn draw_number(digit: usize, all: Rect) {
    let radius = all.h * 0.28;
    draw::fill(all, radius, &NSColor::blackColor().colorWithAlphaComponent(0.85));
    draw::outline(all, radius, &NSColor::whiteColor().colorWithAlphaComponent(0.75));
    let font = NSFont::boldSystemFontOfSize((all.h * 0.72).round());
    let text = digit.to_string();
    draw::text(&text, all, &font, &NSColor::whiteColor(), NSTextAlignment::Center);
}

/// Shows a label from `x` on, `width` wide and centered on `middle`. It is drawn
/// again only if it looks different, as that costs far more than moving it.
struct Caption {
    label: Layer,
    text: RefCell<Option<(Label, Picture)>>,
}

impl Caption {
    fn new(root: &CALayer) -> Self {
        Self { label: Layer::on(root), text: RefCell::default() }
    }
}

fn update_label(
    layers: &Caption,
    config: &Config,
    text: &str,
    (x, width): (f64, f64),
    middle: f64,
    density: f64,
) {
    let ink = ink(config);
    let Some(color) = draw::components(&ink) else { return };
    let font_size = (config.height / 4.0).clamp(11.0, 14.0).round();
    let label = Label { text: app::shorten(text, 200), width, font_size, density, color };
    let font = NSFont::systemFontOfSize(font_size);
    // Room for one line, in whole pixels.
    let pixels = |points: f64| (points * density).ceil() / density;
    let size = (pixels(width), pixels((font_size * 1.4).ceil()));
    let mut drawn = layers.text.borrow_mut();
    if drawn.as_ref().is_none_or(|(old, _)| *old != label) {
        let picture = icons::drawing(size, density, |all| {
            draw::text(&label.text, all, &font, &ink, NSTextAlignment::Left);
        });
        *drawn = picture.map(|picture| (label, picture));
    }
    if let Some((_, picture)) = drawn.as_ref() {
        // Between pixels, text would be blurred.
        let snap = |v: f64| (v * density).round() / density;
        let frame = Rect::new(snap(x), snap(middle - size.1 / 2.0), size.0, size.1);
        layers.label.picture(frame, picture);
    }
}

/// Between a slice and the top and bottom of the shelf.
const SLICE_MARGIN: f64 = 5.0;

/// Between the statistics or the last slice and the end of the shelf, clear of the rounded corner.
fn end_margin(config: &Config) -> f64 {
    PADDING.max(corner_radius(config) * 0.5) + 4.0
}

/// How far badges stick out above their icon, at normal size.
const BADGE_RISE: f64 = 3.5;
/// Of badges and counts, at normal size.
const PILL_HEIGHT: f64 = 14.0;

/// The icon within a button that is magnified by `scale`. Icons grow upwards
/// from a common baseline.
fn icon_frame(button: Rect, icon_size: f64, scale: f64) -> Rect {
    let normal = icon_size.min(button.w / scale - 6.0);
    let bottom = button.center().1 - 1.5 + normal / 2.0;
    let size = normal * scale;
    Rect::new(button.center().0 - size / 2.0, bottom - size, size, size)
}

/// Icons of minimized windows are smaller and paler than others.
const MINIMIZED_SIZE: f64 = 0.78;
const MINIMIZED_OPACITY: f64 = 0.6;

/// Icons of apps have this much empty space above them, in their own height.
const ICON_EDGE: f64 = 0.09;

/// Shrinks an icon towards the middle of its lower edge.
fn smaller(icon: Rect, share: f64) -> Rect {
    let size = icon.w * share;
    let bottom = icon.bottom() - (icon.h - size) / 4.0;
    Rect::new(icon.center().0 - size / 2.0, bottom - size, size, size)
}

/// What dust takes from an icon's opacity at most.
const MOST_FADED: f64 = 0.65;

/// An icon jumps this often to say that something is done.
const JUMPS: f64 = 4.0;
const JUMP_TIME: f64 = JUMPS * 0.55;

/// How high an icon is after so many seconds, from 0 to 1. Each jump is a bit
/// lower than the one before.
fn jump(seconds: f64) -> f64 {
    let jumps = seconds / JUMP_TIME * JUMPS;
    if !(0.0..JUMPS).contains(&jumps) {
        return 0.0;
    }
    hop(jumps) * (1.0 - 0.18 * jumps.floor())
}

/// One jump of a starting app takes this long.
const BOUNCE_TIME: f64 = 0.65;

/// How high a jumping thing is after so many jumps, from 0 to 1.
fn hop(jumps: f64) -> f64 {
    let t = jumps.fract();
    4.0 * t * (1.0 - t)
}

/// What the button looks like: a path, or one of the names in `icons`.
fn icon_of(item: &Item) -> Option<&str> {
    match item.kind {
        Kind::App | Kind::Folder => item.path.as_deref(),
        Kind::Launcher => Some(icons::START),
        Kind::Warning => Some(icons::WARNING),
        // Drawn from what is in it.
        Kind::Jar { .. } => None,
        Kind::Trash { full: false } => Some(icons::TRASH),
        Kind::Trash { full: true } => Some(icons::FULL_TRASH),
    }
}

fn active_target(item: &Item) -> f64 {
    if item.active { 1.0 } else { 0.0 }
}

/// Enough for the window server to send clicks, too little to see.
const BARELY: f64 = 0.01;

fn corner_radius(config: &Config) -> f64 {
    config.height / 2.0 * config.corner_rounding / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_leaves_room_for_the_mark_and_stays_on_its_button() {
        let icon = Rect::new(8.0, 10.0, 28.0, 28.0);
        let place = count_place(icon, 2.0, (17.0, 14.0), 1.0);
        assert_eq!((place.x, place.right()), (4.0, 21.0));
        assert!(place.bottom() < 44.0, "above the line of the active app");
        let small = count_place(Rect::new(4.0, 10.0, 28.0, 28.0), 2.0, (17.0, 14.0), 1.0);
        assert_eq!(small.x, 2.0);
    }

    #[test]
    fn a_dot_makes_way_for_the_line_of_the_active_app() {
        let plate = Rect::new(2.0, 4.0, 40.0, 40.0);
        assert_eq!(dot_place(plate, 0.0, 0, 1).center().0, 22.0);
        assert_eq!(dot_place(plate, 0.0, 1, 3).center().0, 22.0);
        assert_eq!(dot_place(plate, 0.0, 0, 2).center().0, 18.5);
        let beside = dot_place(plate, 1.0, 0, 1);
        assert!(beside.x > 22.0 + LINE / 2.0 && beside.right() < plate.right());
        assert!(beside.bottom() < 48.0);
    }

    #[test]
    fn a_number_stays_clear_of_the_badge() {
        let icon = Rect::new(8.0, 5.0, 20.0, 20.0);
        let place = |badge| number_place(icon, 0.0, 14.0, 1.0, badge);
        let usual = place(None);
        assert_eq!((usual.right(), usual.y), (16.4, 1.5), "over the upper left corner");
        let badge = |x| Some(Rect::new(x, 1.5, 32.0 - x, 14.0));
        assert_eq!(place(badge(18.0)), usual);
        assert_eq!(place(badge(14.0)), Rect::new(1.5, 1.5, 14.0, 14.0), "aside");
        assert_eq!(place(badge(8.0)), Rect::new(0.0, 15.5, 14.0, 14.0), "below");
    }
}
