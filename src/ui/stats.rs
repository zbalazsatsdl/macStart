//! What the statistics at both ends of the bar look like: two lines of meters with
//! their numbers in them, as in htop.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2_app_kit::{NSColor, NSFont, NSTextAlignment};
use objc2_quartz_core::CALayer;

use super::icons::Picture;
use super::layers::Layer;
use super::{draw, icons};
use crate::geometry::Rect;
use crate::stats::{Figure, Figures};

/// Between a label and its meter.
const LABEL_SPACE: f64 = 4.0;
/// Between the two columns.
const COLUMN_SPACE: f64 = 10.0;
/// Between the two lines.
const LINE_SPACE: f64 = 2.0;
/// Between a number and the ends of its meter.
const PAD: f64 = 4.0;

/// Sizes that depend on the height of the bar only. They have room for any number, so
/// that no icon moves when a number gets longer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    font: f64,
    line: f64,
    /// The label and the meter of each column.
    columns: [(f64, f64); 2],
}

impl Sizes {
    pub fn new(bar_height: f64) -> Self {
        let font = (bar_height / 4.8).clamp(9.0, 13.0).round();
        let widest = |texts: &[&str], font: &NSFont| {
            texts.iter().map(|text| draw::text_size(text, font).0).fold(0.0, f64::max)
        };
        let column = |labels: &[&str], numbers: &[&str]| {
            (widest(labels, &label_font(font)), widest(numbers, &number_font(font)) + 2.0 * PAD)
        };
        Self {
            font,
            line: (font * 1.4).ceil(),
            columns: [
                column(&["Mem", "Swp"], &["88.8/888G", "888M/8.8G"]),
                column(&["CPU", "App"], &["100%", "888M"]),
            ],
        }
    }

    pub fn size(&self) -> (f64, f64) {
        let columns: f64 =
            self.columns.iter().map(|(label, meter)| label + LABEL_SPACE + meter).sum();
        (columns + COLUMN_SPACE, 2.0 * self.line + LINE_SPACE)
    }
}

fn label_font(size: f64) -> Retained<NSFont> {
    NSFont::systemFontOfSize(size)
}

/// All digits are equally wide, so that they do not jump about.
fn number_font(size: f64) -> Retained<NSFont> {
    NSFont::monospacedDigitSystemFontOfSize_weight(size, 0.0)
}

/// Everything that decides how they look.
#[derive(PartialEq)]
struct Look {
    figures: Figures,
    sizes: Sizes,
    density: f64,
    /// Red, green, blue and alpha.
    ink: [f64; 4],
}

pub struct StatsLayer {
    layer: Layer,
    /// As they were last drawn, so that they are only drawn when they change.
    drawn: RefCell<Option<(Look, Picture)>>,
}

impl StatsLayer {
    pub fn new(root: &CALayer) -> Self {
        Self { layer: Layer::on(root), drawn: RefCell::default() }
    }

    pub fn hide(&self) {
        self.layer.hide();
        self.drawn.take();
    }

    /// Shows them from `x` on, centered on `middle`.
    pub fn show(
        &self,
        figures: &Figures,
        sizes: Sizes,
        (x, middle): (f64, f64),
        ink: &NSColor,
        density: f64,
    ) {
        let Some(color) = draw::components(ink) else { return };
        let look = Look { figures: figures.clone(), sizes, density, ink: color };
        let mut drawn = self.drawn.borrow_mut();
        if drawn.as_ref().is_none_or(|(old, _)| *old != look) {
            let picture = icons::drawing(sizes.size(), density, |_| draw_all(&look, ink));
            *drawn = picture.map(|picture| (look, picture));
        }
        if let Some((_, picture)) = drawn.as_ref() {
            // Between pixels, text would be blurred. The picture has whole pixels.
            let snap = |v: f64| (v * density).round() / density;
            let (w, h) = sizes.size();
            let up = |v: f64| (v * density).ceil() / density;
            self.layer.picture(Rect::new(snap(x), snap(middle - h / 2.0), up(w), up(h)), picture);
        }
    }
}

fn draw_all(look: &Look, ink: &NSColor) {
    let Figures { memory, swap, cpu, own, .. } = &look.figures;
    let columns = [
        [(memory, NSColor::systemGreenColor()), (swap, NSColor::systemOrangeColor())],
        [(cpu, NSColor::systemBlueColor()), (own, NSColor::clearColor())],
    ];
    let mut x = 0.0;
    for (column, (label, meter)) in columns.iter().zip(look.sizes.columns) {
        let mut y = 0.0;
        for (figure, color) in column {
            let label = Rect::new(x, y, label, look.sizes.line);
            let meter = Rect::new(label.right() + LABEL_SPACE, y, meter, look.sizes.line);
            draw_figure(figure, label, meter, look.sizes.font, color, ink);
            y += look.sizes.line + LINE_SPACE;
        }
        x += label + LABEL_SPACE + meter + COLUMN_SPACE;
    }
}

fn draw_figure(
    figure: &Figure,
    label: Rect,
    meter: Rect,
    font: f64,
    color: &NSColor,
    ink: &NSColor,
) {
    let paler = ink.colorWithAlphaComponent(0.65);
    draw::text(&figure.label, label, &label_font(font), &paler, NSTextAlignment::Left);
    if let Some(percent) = figure.percent {
        const RADIUS: f64 = 3.0;
        draw::fill(meter, RADIUS, &ink.colorWithAlphaComponent(0.14));
        let full = Rect { w: meter.w * f64::from(percent) / 100.0, ..meter };
        // The number has to show on both parts.
        let color = color.colorWithAlphaComponent(0.55);
        draw::clipped(meter, RADIUS, || draw::fill(full, 0.0, &color));
    }
    let number = meter.inset(PAD, 0.0);
    draw::text(&figure.text, number, &number_font(font), ink, NSTextAlignment::Right);
}

#[derive(PartialEq)]
struct DiskLook {
    disks: Vec<Figure>,
    width: f64,
    sizes: Sizes,
    density: f64,
    ink: [f64; 4],
}

pub struct DiskLayer {
    layer: Layer,
    drawn: RefCell<Option<(DiskLook, Picture)>>,
}

impl DiskLayer {
    pub fn new(root: &CALayer) -> Self {
        Self { layer: Layer::on(root), drawn: RefCell::default() }
    }

    pub fn hide(&self) {
        self.layer.hide();
    }

    pub fn show(&self, disks: &[Figure], sizes: Sizes, frame: Rect, ink: &NSColor, density: f64) {
        let Some(color) = draw::components(ink) else { return };
        let mut drawn = self.drawn.borrow_mut();
        if drawn.as_ref().is_none_or(|(old, _)| {
            old.disks != disks
                || old.width != frame.w
                || old.sizes != sizes
                || old.ink != color
                || old.density != density
        }) {
            let look =
                DiskLook { disks: disks.to_vec(), width: frame.w, sizes, density, ink: color };
            let picture = icons::drawing((frame.w, frame.h), density, |_| {
                for (i, disk) in disks.iter().enumerate() {
                    let x = (i / 2) as f64 * DISK_COLUMN;
                    let width = (frame.w - x).min(DISK_COLUMN - COLUMN_SPACE);
                    if width < 115.0 {
                        break;
                    }
                    let y = (i % 2) as f64 * (sizes.line + LINE_SPACE);
                    let label = Rect::new(x, y, (width * 0.25).floor(), sizes.line);
                    let meter = Rect::new(
                        label.right() + LABEL_SPACE,
                        y,
                        width - label.w - LABEL_SPACE,
                        sizes.line,
                    );
                    draw_figure(disk, label, meter, sizes.font, &NSColor::systemBlueColor(), ink);
                }
            });
            *drawn = picture.map(|picture| (look, picture));
        }
        if let Some((_, picture)) = drawn.as_ref() {
            self.layer.picture(frame, picture);
        }
    }
}

pub const DISK_COLUMN: f64 = 240.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_lines_fit_on_the_lowest_bar() {
        use crate::config::HEIGHT;
        for height in [HEIGHT.0, 48.0, HEIGHT.1] {
            let size = Sizes::new(height).size();
            assert!(size.1 <= height - 4.0, "{height}: {size:?}");
            assert!(size.0 < 240.0, "{height}: {size:?}");
        }
    }
}
