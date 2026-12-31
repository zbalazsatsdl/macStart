//! The settings window. Every change takes effect at once.

use std::cell::{Cell, OnceCell};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSBackingStoreType, NSButton, NSColorPanel, NSColorSpace,
    NSColorWell, NSColorWellStyle, NSControlStateValueOff, NSControlStateValueOn, NSFont,
    NSGridCell, NSGridCellPlacement, NSGridRowAlignment, NSGridView, NSImage, NSLayoutAttribute,
    NSSegmentSwitchTracking, NSSegmentedControl, NSSlider, NSStackView, NSTabViewController,
    NSTabViewControllerTabStyle, NSTabViewItem, NSTextField, NSView, NSViewController, NSWindow,
    NSWindowStyleMask, NSWindowToolbarStyle,
};
use objc2_foundation::{NSArray, NSObject, NSPoint, NSRect, NSSize, NSString, ns_string};

use super::draw;
use crate::app;
use crate::config::{
    Alignment, Color, Combine, Config, DUST_HOURS, GAP, HEIGHT, ICON_MARGIN, MAGNIFICATION,
    MIN_ICON, NumberKeys, PREDEFINED, PinsOn, QUIET_SECONDS, is_pinned,
};

/// What the window shows that is not in the settings file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    pub starts_at_login: bool,
    pub may_control_windows: bool,
    pub may_preview_windows: bool,
}

struct Widgets {
    height: (Retained<NSSlider>, Retained<NSTextField>),
    gap: (Retained<NSSlider>, Retained<NSTextField>),
    icon_size: (Retained<NSSlider>, Retained<NSTextField>),
    magnification: (Retained<NSSlider>, Retained<NSTextField>),
    color: (Retained<NSSegmentedControl>, Retained<NSColorWell>),
    transparency: (Retained<NSSlider>, Retained<NSTextField>),
    outline_color: (Retained<NSSegmentedControl>, Retained<NSColorWell>),
    outline_opacity: (Retained<NSSlider>, Retained<NSTextField>),
    rounding: (Retained<NSSlider>, Retained<NSTextField>),
    alignment: Retained<NSSegmentedControl>,
    combine: Retained<NSSegmentedControl>,
    number_keys: Retained<NSSegmentedControl>,
    dust: (Retained<NSSlider>, Retained<NSTextField>),
    quiet: (Retained<NSSlider>, Retained<NSTextField>),
    /// A box for each of `PREDEFINED`, in its order.
    predefined: Vec<Retained<NSButton>>,
    pins_everywhere: Retained<NSButton>,
    keep_clear: Retained<NSButton>,
    hide_dock: Retained<NSButton>,
    login: Retained<NSButton>,
    jars: Retained<NSButton>,
    throwing: Retained<NSButton>,
    heat: Retained<NSButton>,
    cobwebs: Retained<NSButton>,
    penguin: Retained<NSButton>,
    counts: Retained<NSButton>,
    stats: Retained<NSButton>,
    stats_everywhere: Retained<NSButton>,
    suggest_pairs: Retained<NSButton>,
    control: Retained<NSButton>,
    previews: Retained<NSButton>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MacStartSettings"]
    #[ivars = OnceCell<Widgets>]
    struct Target;

    impl Target {
        #[unsafe(method(changed:))]
        fn changed(&self, _sender: Option<&AnyObject>) {
            if let (Some(widgets), Some(app)) = (self.ivars().get(), app::controller()) {
                app.change_settings(|config| widgets.read(config));
            }
        }

        /// Picking a color is enough to use it.
        #[unsafe(method(pickColor:))]
        fn pick_color(&self, sender: Option<&AnyObject>) {
            if let Some(widgets) = self.ivars().get() {
                widgets.color.0.setSelectedSegment(CUSTOM);
            }
            self.changed(sel!(changed:), sender);
        }

        #[unsafe(method(pickOutline:))]
        fn pick_outline(&self, sender: Option<&AnyObject>) {
            if let Some(widgets) = self.ivars().get() {
                widgets.outline_color.0.setSelectedSegment(CUSTOM);
            }
            self.changed(sel!(changed:), sender);
        }

        #[unsafe(method(reset:))]
        fn reset(&self, _sender: Option<&AnyObject>) {
            if let Some(app) = app::controller() {
                app.change_settings(Config::reset_appearance);
            }
        }

        #[unsafe(method(toggleLogin:))]
        fn toggle_login(&self, _sender: Option<&AnyObject>) {
            if let Some(app) = app::controller() {
                app.toggle_login_item();
            }
        }

        /// Not part of `changed:`, since pins have to be resolved again.
        #[unsafe(method(togglePredefined:))]
        fn toggle_predefined(&self, sender: Option<&NSButton>) {
            if let (Some(button), Some(app)) = (sender, app::controller())
                && let Some((key, _)) = PREDEFINED.get(button.tag() as usize)
            {
                app.set_pinned(key, is_on(button));
            }
        }

        #[unsafe(method(allowControl:))]
        fn allow_control(&self, _sender: Option<&AnyObject>) {
            crate::platform::ax::request_trust();
        }

        #[unsafe(method(allowPreviews:))]
        fn allow_previews(&self, _sender: Option<&AnyObject>) {
            crate::platform::thumbnails::request_access();
        }
    }
);

/// What "Custom" means until the user picks a color.
const FIRST_COLOR: Color = Color { r: 0x1e, g: 0x5a, b: 0xa8 };

/// The segment for a color of the user's own.
const CUSTOM: isize = 1;

impl Widgets {
    /// Copies what the user set into the config.
    fn read(&self, c: &mut Config) {
        let height = self.height.0.doubleValue().round();
        let icon_size = self.icon_size.0.doubleValue();
        if height != c.height {
            c.scale_to_height(height);
        } else if icon_size != c.icon_size {
            c.icon_size = icon_size.round();
        }
        c.gap = self.gap.0.doubleValue().round();
        c.magnification = (self.magnification.0.doubleValue() * 10.0).round() / 10.0;
        c.color = chosen_color(&self.color);
        c.outline_color = chosen_color(&self.outline_color);
        c.outline_opacity = self.outline_opacity.0.doubleValue().round();
        c.transparency = self.transparency.0.doubleValue().round();
        c.corner_rounding = self.rounding.0.doubleValue().round();
        c.dust_hours = self.dust.0.doubleValue().round();
        c.quiet_seconds = self.quiet.0.doubleValue().round();
        c.alignment = match self.alignment.selectedSegment() {
            0 => Alignment::Left,
            _ => Alignment::Center,
        };
        c.combine = match self.combine.selectedSegment() {
            1 => Combine::WhenFull,
            2 => Combine::Never,
            _ => Combine::Always,
        };
        c.number_keys = match self.number_keys.selectedSegment() {
            0 => NumberKeys::Off,
            2 => NumberKeys::Option,
            3 => NumberKeys::OptionCommand,
            _ => NumberKeys::ControlOption,
        };
        c.pins_on = match is_on(&self.pins_everywhere) {
            true => PinsOn::AllMonitors,
            false => PinsOn::PrimaryMonitor,
        };
        c.keep_windows_clear = is_on(&self.keep_clear);
        c.hide_system_dock = is_on(&self.hide_dock);
        c.window_jars = is_on(&self.jars);
        c.throwing = is_on(&self.throwing);
        c.heat = is_on(&self.heat);
        c.cobwebs = is_on(&self.cobwebs);
        c.penguin = is_on(&self.penguin);
        c.counts = is_on(&self.counts);
        c.stats = is_on(&self.stats);
        c.stats_everywhere = is_on(&self.stats_everywhere);
        c.suggest_pairs = is_on(&self.suggest_pairs);
    }

    fn show(&self, c: &Config, status: Status) {
        let set = |(slider, label): &(Retained<NSSlider>, Retained<NSTextField>),
                   value: f64,
                   text: String| {
            slider.setDoubleValue(value);
            label.setStringValue(&NSString::from_str(&text));
        };
        set(&self.height, c.height, format!("{:.0} pt", c.height));
        set(&self.gap, c.gap, format!("{:.0} pt", c.gap));
        self.icon_size.0.setMaxValue(c.height - ICON_MARGIN);
        set(&self.icon_size, c.icon_size, format!("{:.0} pt", c.icon_size));
        let magnification = match c.magnification {
            m if m > 1.0 => format!("{m:.1}×"),
            _ => "Off".to_owned(),
        };
        set(&self.magnification, c.magnification, magnification);
        for ((choice, well), color) in
            [(&self.color, c.color), (&self.outline_color, c.outline_color)]
        {
            choice.setSelectedSegment(if color.is_some() { CUSTOM } else { 0 });
            // Setting the color that is being picked would disturb the color panel.
            if let Some(color) = color.filter(|c| shown_color(well) != Some(*c)) {
                well.setColor(&draw::color(color));
            }
        }
        set(&self.outline_opacity, c.outline_opacity, format!("{:.0}%", c.outline_opacity));
        set(&self.transparency, c.transparency, format!("{:.0}%", c.transparency));
        set(&self.rounding, c.corner_rounding, format!("{:.0}%", c.corner_rounding));
        let hours = match c.dust_hours {
            h if h > 0.0 => format!("{h:.0} h"),
            _ => "Never".to_owned(),
        };
        set(&self.dust, c.dust_hours, hours);
        set(&self.quiet, c.quiet_seconds, format!("{:.0} s", c.quiet_seconds));
        self.alignment.setSelectedSegment(match c.alignment {
            Alignment::Left => 0,
            Alignment::Center => 1,
        });
        self.combine.setSelectedSegment(match c.combine {
            Combine::Always => 0,
            Combine::WhenFull => 1,
            Combine::Never => 2,
        });
        self.number_keys.setSelectedSegment(match c.number_keys {
            NumberKeys::Off => 0,
            NumberKeys::ControlOption => 1,
            NumberKeys::Option => 2,
            NumberKeys::OptionCommand => 3,
        });
        let pins = c.pins.as_deref().unwrap_or_default();
        for (button, (key, _)) in self.predefined.iter().zip(PREDEFINED) {
            // A disabled box is that of an app that is not installed.
            set_on(button, button.isEnabled() && is_pinned(pins, key));
        }
        set_on(&self.pins_everywhere, c.pins_on == PinsOn::AllMonitors);
        set_on(&self.keep_clear, c.keep_windows_clear);
        set_on(&self.hide_dock, c.hide_system_dock);
        set_on(&self.jars, c.window_jars);
        set_on(&self.throwing, c.throwing);
        set_on(&self.heat, c.heat);
        set_on(&self.cobwebs, c.cobwebs);
        set_on(&self.penguin, c.penguin);
        set_on(&self.counts, c.counts);
        set_on(&self.stats, c.stats);
        set_on(&self.stats_everywhere, c.stats_everywhere);
        self.stats_everywhere.setEnabled(c.stats);
        set_on(&self.suggest_pairs, c.suggest_pairs);
        set_on(&self.login, status.starts_at_login);
        for (button, allowed) in [
            (&self.control, status.may_control_windows),
            (&self.previews, status.may_preview_windows),
        ] {
            button.setEnabled(!allowed);
            button.setTitle(if allowed { ns_string!("Allowed") } else { ns_string!("Allow…") });
        }
    }
}

fn chosen_color(
    (choice, well): &(Retained<NSSegmentedControl>, Retained<NSColorWell>),
) -> Option<Color> {
    (choice.selectedSegment() == CUSTOM).then(|| shown_color(well)).flatten()
}

fn shown_color(well: &NSColorWell) -> Option<Color> {
    let color = well.color().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let byte = |v: f64| (v * 255.0).round() as u8;
    Some(Color {
        r: byte(color.redComponent()),
        g: byte(color.greenComponent()),
        b: byte(color.blueComponent()),
    })
}

fn is_on(button: &NSButton) -> bool {
    button.state() == NSControlStateValueOn
}

fn set_on(button: &NSButton, on: bool) {
    button.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
}

pub struct SettingsWindow {
    window: Retained<NSWindow>,
    pages: Retained<NSTabViewController>,
    /// Controls do not retain their target.
    target: Retained<Target>,
    status: Cell<Option<Status>>,
}

impl SettingsWindow {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let target = Target::alloc(mtm).set_ivars(OnceCell::new());
        // SAFETY: plain NSObject init.
        let target: Retained<Target> = unsafe { msg_send![super(target), init] };
        let builder = Builder { mtm, target: &target };

        let widgets = Widgets {
            height: builder.slider(HEIGHT),
            gap: builder.slider((0.0, GAP)),
            icon_size: builder.slider((MIN_ICON, HEIGHT.1 - ICON_MARGIN)),
            magnification: builder.slider(MAGNIFICATION),
            color: (
                builder.segments(&["Automatic", "Custom"]),
                builder.color_well("Custom background color", sel!(pickColor:)),
            ),
            outline_color: (
                builder.segments(&["Automatic", "Custom"]),
                builder.color_well("Custom outline color", sel!(pickOutline:)),
            ),
            outline_opacity: builder.slider((0.0, 100.0)),
            transparency: builder.slider((0.0, 100.0)),
            rounding: builder.slider((0.0, 100.0)),
            alignment: builder.segments(&["Left", "Center"]),
            combine: builder.segments(&["Always", "When full", "Never"]),
            number_keys: builder.segments(&["Off", "⌃⌥", "⌥", "⌥⌘"]),
            dust: builder.slider((0.0, DUST_HOURS)),
            quiet: builder.slider(QUIET_SECONDS),
            predefined: builder.predefined(),
            pins_everywhere: builder.checkbox("Show pinned apps on all monitors", sel!(changed:)),
            keep_clear: builder.checkbox("Keep zoomed windows above the bar", sel!(changed:)),
            hide_dock: builder.checkbox("Hide the macOS Dock", sel!(changed:)),
            login: builder.checkbox("Start at login", sel!(toggleLogin:)),
            jars: builder.checkbox("Window jars", sel!(changed:)),
            throwing: builder.checkbox("Throw icons to other monitors", sel!(changed:)),
            heat: builder.checkbox("Busy apps glow", sel!(changed:)),
            cobwebs: builder.checkbox("Cobwebs on forgotten apps", sel!(changed:)),
            penguin: builder.checkbox("Penguin surfs on magnified icons", sel!(changed:)),
            counts: builder.checkbox("Count tabs and windows", sel!(changed:)),
            stats: builder.checkbox("Memory and processor use", sel!(changed:)),
            stats_everywhere: builder
                .checkbox("Memory and processor use on all monitors", sel!(changed:)),
            suggest_pairs: builder.checkbox("Suggest windows to pair", sel!(changed:)),
            control: builder.button("Allow…", sel!(allowControl:)),
            previews: builder.button("Allow…", sel!(allowPreviews:)),
        };
        let reset = builder.button("Reset Appearance", sel!(reset:));

        let w = &widgets;
        let predefined = builder.side_by_side(&w.predefined);
        let general = builder.grid(&[
            ("Startup:", &w.login, None),
            ("Always show:", &predefined, None),
            ("Pinned apps:", &w.pins_everywhere, None),
            ("Windows:", &w.keep_clear, None),
            ("Dock:", &w.hide_dock, None),
            ("Control other apps' windows:", &w.control, None),
            ("See window contents:", &w.previews, None),
        ]);
        start_group(&general, 5);
        let appearance = builder.grid(&[
            ("Bar height:", &w.height.0, Some(&w.height.1)),
            ("Gap to screen edges:", &w.gap.0, Some(&w.gap.1)),
            ("Icon size:", &w.icon_size.0, Some(&w.icon_size.1)),
            ("Magnification:", &w.magnification.0, Some(&w.magnification.1)),
            ("Background color:", &w.color.0, Some(&w.color.1)),
            ("Background transparency:", &w.transparency.0, Some(&w.transparency.1)),
            ("Outline color:", &w.outline_color.0, Some(&w.outline_color.1)),
            ("Outline opacity:", &w.outline_opacity.0, Some(&w.outline_opacity.1)),
            ("Corner rounding:", &w.rounding.0, Some(&w.rounding.1)),
            ("Icon position:", &w.alignment, None),
            ("Combine windows:", &w.combine, None),
            ("", &reset, None),
        ]);
        // Color wells have no text, so they have no baseline to align.
        for index in [4, 6] {
            let color_row = appearance.rowAtIndex(index);
            color_row.setRowAlignment(NSGridRowAlignment::None);
            color_row.setYPlacement(NSGridCellPlacement::Center);
        }
        let extras = builder.grid(&[
            ("Number keys:", &w.number_keys, None),
            ("Unused icons fade after:", &w.dust.0, Some(&w.dust.1)),
            ("Done when quiet for:", &w.quiet.0, Some(&w.quiet.1)),
            ("Features:", &w.jars, None),
            ("", &w.throwing, None),
            ("", &w.heat, None),
            ("", &w.cobwebs, None),
            ("", &w.penguin, None),
            ("", &w.counts, None),
            ("", &w.stats, None),
            ("", &w.stats_everywhere, None),
            ("", &w.suggest_pairs, None),
        ]);
        start_group(&extras, 3);

        let pages = pages(
            mtm,
            &[
                ("General", "gearshape", &general),
                ("Appearance", "paintbrush", &appearance),
                ("Extras", "sparkles", &extras),
            ],
        );
        // SAFETY: the window is owned by a `Retained`, so closing must not
        // release it.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::ZERO,
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        window.setToolbarStyle(NSWindowToolbarStyle::Preference);
        window.setContentViewController(Some(&pages));
        window.center();
        _ = target.ivars().set(widgets);
        Self { window, pages, target, status: Cell::new(None) }
    }

    pub fn open(&self) {
        let app = NSApplication::sharedApplication(self.window.mtm());
        // The polite `activate` may be refused, because a click on the bar does
        // not make MacStart the active app.
        #[expect(deprecated)]
        app.activateIgnoringOtherApps(true);
        self.window.makeKeyAndOrderFront(None);
    }

    pub fn is_open(&self) -> bool {
        self.window.isVisible()
    }

    /// The window with each of its pages in turn, for drawing them without
    /// showing them.
    pub fn each_page<E>(
        &self,
        mut f: impl FnMut(&str, &NSWindow) -> Result<(), E>,
    ) -> Result<(), E> {
        for (i, page) in self.pages.tabViewItems().iter().enumerate() {
            self.pages.setSelectedTabViewItemIndex(i as isize);
            f(&page.label().to_string(), &self.window)?;
        }
        Ok(())
    }

    /// What the window says about the system.
    pub fn status(&self) -> Option<Status> {
        self.status.get()
    }

    pub fn show(&self, config: &Config, status: Status) {
        self.status.set(Some(status));
        if let Some(widgets) = self.target.ivars().get() {
            widgets.show(config, status);
        }
    }
}

impl Drop for SettingsWindow {
    /// The color panel is of no use without the window.
    fn drop(&mut self) {
        let mtm = self.window.mtm();
        if NSColorPanel::sharedColorPanelExists(mtm) {
            NSColorPanel::sharedColorPanel(mtm).close();
        }
    }
}

/// Leaves some room above a row.
fn start_group(grid: &NSGridView, row: isize) {
    grid.rowAtIndex(row).setTopPadding(14.0);
}

/// One page for each title, symbol and content, to choose from in the toolbar.
/// They are equally wide, so that only the height changes with the page.
fn pages(
    mtm: MainThreadMarker,
    contents: &[(&str, &str, &NSGridView)],
) -> Retained<NSTabViewController> {
    const MARGIN: f64 = 24.0;
    let widest = contents.iter().map(|(.., grid)| grid.fittingSize().width).fold(0.0, f64::max);
    let pages = NSTabViewController::new(mtm);
    pages.setTabStyle(NSTabViewControllerTabStyle::Toolbar);
    for (title, symbol, grid) in contents {
        let title = NSString::from_str(title);
        let size = NSSize::new(widest + 2.0 * MARGIN, grid.fittingSize().height + 2.0 * MARGIN);
        let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, size));
        grid.setTranslatesAutoresizingMaskIntoConstraints(false);
        view.addSubview(grid);
        // Not to the bottom, as the window takes a moment to get its new height.
        grid.topAnchor()
            .constraintEqualToAnchor_constant(&view.topAnchor(), MARGIN)
            .setActive(true);
        grid.centerXAnchor().constraintEqualToAnchor(&view.centerXAnchor()).setActive(true);
        let controller = NSViewController::new(mtm);
        controller.setView(&view);
        controller.setPreferredContentSize(size);
        // The window takes its title from the page.
        controller.setTitle(Some(&title));
        let item = NSTabViewItem::tabViewItemWithViewController(&controller);
        item.setLabel(&title);
        let symbol = NSString::from_str(symbol);
        let image =
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&symbol, Some(&title));
        item.setImage(image.as_deref());
        pages.addTabViewItem(&item);
    }
    pages
}

struct Builder<'a> {
    mtm: MainThreadMarker,
    target: &'a Target,
}

type Row<'a> = (&'a str, &'a NSView, Option<&'a NSView>);

// SAFETY, for all controls: the actions exist on `Target` and take the sender,
// and the target lives as long as the window.
impl Builder<'_> {
    fn slider(&self, (min, max): (f64, f64)) -> (Retained<NSSlider>, Retained<NSTextField>) {
        let slider = unsafe {
            NSSlider::sliderWithValue_minValue_maxValue_target_action(
                min,
                min,
                max,
                Some(self.target),
                Some(sel!(changed:)),
                self.mtm,
            )
        };
        slider.setContinuous(true);
        slider.widthAnchor().constraintEqualToConstant(240.0).setActive(true);
        let value = NSTextField::labelWithString(ns_string!(""), self.mtm);
        value.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(13.0, 0.0)));
        value.widthAnchor().constraintEqualToConstant(48.0).setActive(true);
        (slider, value)
    }

    fn segments(&self, labels: &[&str]) -> Retained<NSSegmentedControl> {
        let labels: Vec<_> = labels.iter().map(|l| NSString::from_str(l)).collect();
        unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &NSArray::from_retained_slice(&labels),
                NSSegmentSwitchTracking::SelectOne,
                Some(self.target),
                Some(sel!(changed:)),
                self.mtm,
            )
        }
    }

    fn color_well(&self, label: &str, action: Sel) -> Retained<NSColorWell> {
        let well = NSColorWell::colorWellWithStyle(NSColorWellStyle::Minimal, self.mtm);
        // Transparency has a slider of its own.
        well.setSupportsAlpha(false);
        well.setColor(&draw::color(FIRST_COLOR));
        well.setAccessibilityLabel(Some(&NSString::from_str(label)));
        unsafe {
            well.setTarget(Some(self.target));
            well.setAction(Some(action));
        }
        well.widthAnchor().constraintEqualToConstant(44.0).setActive(true);
        well.heightAnchor().constraintEqualToConstant(22.0).setActive(true);
        well
    }

    fn checkbox(&self, title: &str, action: Sel) -> Retained<NSButton> {
        let title = NSString::from_str(title);
        unsafe {
            NSButton::checkboxWithTitle_target_action(
                &title,
                Some(self.target),
                Some(action),
                self.mtm,
            )
        }
    }

    fn predefined(&self) -> Vec<Retained<NSButton>> {
        let boxes = PREDEFINED.iter().enumerate().map(|(i, &(key, fallback))| {
            let installed = app::resolve_pins(&[key.to_owned()]).pop();
            let name = installed.as_ref().map_or(fallback, |pin| &pin.name);
            let button = self.checkbox(name, sel!(togglePredefined:));
            button.setTag(i as isize);
            button.setEnabled(installed.is_some());
            button
        });
        boxes.collect()
    }

    /// Puts checkboxes in one row, with their text on one line.
    fn side_by_side(&self, boxes: &[Retained<NSButton>]) -> Retained<NSStackView> {
        let views: Vec<&NSView> = boxes.iter().map(|b| -> &NSView { b }).collect();
        let stack = NSStackView::stackViewWithViews(&NSArray::from_slice(&views), self.mtm);
        stack.setAlignment(NSLayoutAttribute::FirstBaseline);
        stack.setSpacing(16.0);
        stack
    }

    fn button(&self, title: &str, action: Sel) -> Retained<NSButton> {
        let title = NSString::from_str(title);
        unsafe {
            NSButton::buttonWithTitle_target_action(
                &title,
                Some(self.target),
                Some(action),
                self.mtm,
            )
        }
    }

    fn grid(&self, rows: &[Row]) -> Retained<NSGridView> {
        let grid = NSGridView::gridViewWithNumberOfColumns_rows(3, 0, self.mtm);
        for (label, control, value) in rows {
            let empty = NSGridCell::emptyContentView(self.mtm);
            let name = NSTextField::labelWithString(&NSString::from_str(label), self.mtm);
            if !label.is_empty() {
                // For VoiceOver.
                control
                    .setAccessibilityLabel(Some(&NSString::from_str(label.trim_end_matches(':'))));
            }
            let cells: [&NSView; 3] = [&name, control, value.unwrap_or(&empty)];
            grid.addRowWithViews(&NSArray::from_slice(&cells));
        }
        grid.setRowSpacing(10.0);
        grid.setColumnSpacing(10.0);
        grid.setRowAlignment(NSGridRowAlignment::FirstBaseline);
        grid.columnAtIndex(0).setXPlacement(NSGridCellPlacement::Trailing);
        grid.columnAtIndex(1).setXPlacement(NSGridCellPlacement::Leading);
        grid
    }
}
