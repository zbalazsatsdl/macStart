//! What the surfing penguin and his water look like.

use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBezierPath, NSColor, NSGradient, NSGraphicsContext, NSLineCapStyle, NSLineJoinStyle,
};
use objc2_foundation::NSPoint;
use objc2_quartz_core::CALayer;

use super::layers::{Layer, Shape, Wash};
use super::{draw, icons};
use crate::config::Color;
use crate::geometry::Rect;
use crate::penguin::{Look, Pose, SNORES, Water};

pub struct PenguinLayers {
    body: Layer,
    heart: Layer,
    snores: [Layer; SNORES],
    splash: Layer,
    /// The water, which is all behind the icons.
    water: Wash,
    shine: Shape,
    foam: Shape,
    bubbles: Shape,
}

impl PenguinLayers {
    pub fn new(root: &CALayer) -> Self {
        let clear = |color, alpha| draw::color(color).colorWithAlphaComponent(alpha);
        let layers = Self {
            body: Layer::on(root),
            heart: Layer::on(root),
            snores: std::array::from_fn(|_| Layer::on(root)),
            splash: Layer::on(root),
            water: Wash::on(
                root,
                0.5,
                &[
                    clear(rgb(0x6c, 0xf0, 0xf3), 0.95),
                    clear(rgb(0x00, 0xd6, 0xee), 0.95),
                    clear(rgb(0x18, 0xc2, 0xec), 0.85),
                    clear(rgb(0x18, 0xc2, 0xec), 0.0),
                ],
            ),
            shine: Shape::filled(root, 0.5, &clear(rgb(0xb4, 0xf6, 0xf2), 0.8)),
            foam: Shape::line(root, 0.6, &NSColor::whiteColor(), 2.0),
            bubbles: Shape::filled(root, 0.6, &clear(rgb(0xff, 0xff, 0xff), 0.9)),
        };
        // In front of the icons, but behind one that is dragged.
        layers.splash.order(1.4);
        for layer in [&layers.body, &layers.heart].into_iter().chain(&layers.snores) {
            layer.order(1.5);
        }
        layers
    }

    pub fn hide(&self) {
        self.body.hide();
        self.heart.hide();
        self.snores.iter().for_each(Layer::hide);
        self.splash.hide();
        self.water.hide();
        [&self.shine, &self.foam, &self.bubbles].into_iter().for_each(Shape::hide);
    }

    pub fn show_water(&self, water: &Water, opacity: f64, density: f64) {
        let foam = water.foam();
        let top = foam.iter().map(|p| p.1).fold(f64::MAX, f64::min);
        let (level, bottom) = (water.level(), water.bottom());
        let stops = [top, top + 0.45 * (level - top), level, bottom];
        self.water.show(water.body(), &stops, opacity, density);
        self.shine.show(vec![water.shine()], opacity, density);
        self.foam.show(vec![foam], opacity, density);
        // Eight corners are round enough for something this small.
        let round = |(x, y, size): (f64, f64, f64)| {
            let corner = |i: i32| (f64::from(i) * 45.0).to_radians().sin_cos();
            (0..8).map(corner).map(|(a, b)| (x + a * size, y + b * size)).collect()
        };
        self.bubbles.show(water.bubbles().into_iter().map(round).collect(), opacity, density);
    }

    /// Shows him in `frame`, tilted by the slope of the wave. `opacity` is that of
    /// everything.
    pub fn show(&self, look: &Look, frame: Rect, slope: f64, opacity: f64, density: f64) {
        let side = frame.w;
        let name = format!("penguin {:?} {side} {density}", look.pose);
        let body = icons::stamp(name, density, || (side, side), |all| draw_penguin(look.pose, all));
        if let Some((picture, _)) = body {
            self.body.picture(frame, &picture);
            self.body.turn(look.turn + slope * look.slope, look.faces_left);
            self.body.opacity(opacity);
        }
        let (w, h) = (side * SPLASH_SIZE.0, side * SPLASH_SIZE.1);
        let splash =
            icons::stamp(format!("splash {side} {density}"), density, || (w, h), draw_splash);
        if let Some((picture, _)) = splash.filter(|_| look.splash > 0.0) {
            // It stays on the water when he jumps, and is as high as it is strong.
            let (bottom, h) = (frame.bottom() + side * (look.lift + 0.02), h * look.splash);
            let place = Rect::new(frame.center().0 - w / 2.0, bottom - h, w, h);
            self.splash.picture(place, &picture);
            self.splash.opacity(opacity * look.splash.sqrt());
        } else {
            self.splash.hide();
        }
        let ahead = if look.faces_left { -1.0 } else { 1.0 };
        // Something small that rises from his head and fades.
        let rise = |layer: &Layer,
                    name: &str,
                    t: Option<f64>,
                    (x, y, size): (f64, f64, f64),
                    draw: fn(Rect)| {
            let largest = size * side;
            let stamp = |_| {
                let name = format!("{name} {side} {density}");
                icons::stamp(name, density, || (largest, largest), draw)
            };
            let Some((t, (picture, _))) = t.and_then(|t| Some((t, stamp(t)?))) else {
                layer.hide();
                return;
            };
            let size = largest * (0.55 + 0.45 * (t * 3.0).min(1.0));
            let x = frame.center().0 + ahead * side * (x + 0.05 * (t * 7.0).sin());
            let y = (frame.y + side * (y - 0.45 * t)).max(size / 2.0);
            layer.picture(Rect::new(x - size / 2.0, y - size / 2.0, size, size), &picture);
            layer.opacity(opacity * (t * 6.0).min((1.0 - t) * 3.0).clamp(0.0, 1.0));
        };
        rise(&self.heart, "heart", look.heart, (0.38, 0.32, 0.40), draw_heart);
        for (layer, t) in self.snores.iter().zip(look.snores) {
            rise(layer, "snore", t, (0.33, 0.42, 0.15), draw_snore);
        }
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b }
}

const COAT: Pair = (rgb(0x12, 0x3a, 0x5c), rgb(0x05, 0x1d, 0x35));
const GLOSS: Color = rgb(0x4e, 0x7b, 0x9c);
const WHITE: Pair = (rgb(0xff, 0xff, 0xff), rgb(0xf3, 0xef, 0xe4));
const BEAK: Pair = (rgb(0xff, 0xb3, 0x3c), rgb(0xf2, 0x76, 0x1c));
const BLUSH: Pair = (rgb(0xff, 0xb0, 0xac), rgb(0xff, 0x9c, 0x9c));
const SCARF: Pair = (rgb(0xf0, 0x3a, 0x48), rgb(0xc4, 0x1a, 0x30));
const BOARD: Pair = (rgb(0xff, 0xdc, 0x72), rgb(0xff, 0x92, 0x2e));
const RIM: Color = rgb(0xd9, 0x62, 0x1c);
const STRIPE: Pair = (rgb(0xff, 0x62, 0x50), rgb(0xee, 0x44, 0x3a));
const EYE: Color = rgb(0x0a, 0x1c, 0x30);
const SPLASH: Color = rgb(0x9f, 0xe6, 0xf2);

/// Upper and lower color.
type Pair = (Color, Color);

/// Draws in a square with sides of 1, whatever its real size.
#[derive(Clone, Copy)]
struct Pen {
    all: Rect,
    side: f64,
    /// The light edge that goes behind everything, instead of the colors.
    edge: bool,
}

impl Pen {
    fn at(&self, (x, y): (f64, f64)) -> NSPoint {
        NSPoint::new(self.all.x + x * self.side, self.all.y + y * self.side)
    }

    /// An outline of curves, each with its two control points and its end.
    fn path(&self, start: (f64, f64), curves: &[[(f64, f64); 3]]) -> Retained<NSBezierPath> {
        let path = NSBezierPath::bezierPath();
        path.moveToPoint(self.at(start));
        for [a, b, end] in curves {
            path.curveToPoint_controlPoint1_controlPoint2(self.at(*end), self.at(*a), self.at(*b));
        }
        path
    }

    fn fill(&self, path: &NSBezierPath, (upper, lower): Pair) {
        if self.edge {
            path.setLineJoinStyle(NSLineJoinStyle::Round);
            path.setLineWidth(0.035 * self.side);
            NSColor::whiteColor().setStroke();
            path.stroke();
            return;
        }
        let (upper, lower) = (draw::color(upper), draw::color(lower));
        let wash =
            NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &upper, &lower);
        if let Some(wash) = wash {
            // The y axis points down here.
            wash.drawInBezierPath_angle(path, 90.0);
        }
    }

    /// `degrees` turns it counterclockwise around its middle.
    fn oval(&self, middle: (f64, f64), (w, h): (f64, f64), degrees: f64, colors: Pair) {
        let (at, w, h) = (self.at(middle), w * self.side, h * self.side);
        draw::tilted(degrees, (at.x, at.y), || {
            let rect = Rect::new(at.x - w / 2.0, at.y - h / 2.0, w, h);
            self.fill(&NSBezierPath::bezierPathWithOvalInRect(draw::ns(rect)), colors);
        });
    }

    fn line(&self, start: (f64, f64), curve: [(f64, f64); 3], width: f64, color: Color) {
        if self.edge {
            return;
        }
        let path = self.path(start, &[curve]);
        path.setLineCapStyle(NSLineCapStyle::Round);
        path.setLineWidth(width * self.side);
        draw::color(color).setStroke();
        path.stroke();
    }
}

/// He looks at us from the board, which is at the bottom.
fn draw_penguin(pose: Pose, all: Rect) {
    // The edge shows him in front of dark windows.
    for edge in [true, false] {
        let pen = Pen { all, side: all.w, edge };
        draw_board(&pen);
        // The end of the scarf flies behind him.
        let tail = [
            [(0.18, 0.77), (0.14, 0.80), (0.10, 0.845)],
            [(0.15, 0.84), (0.19, 0.86), (0.24, 0.84)],
            [(0.27, 0.80), (0.28, 0.77), (0.27, 0.74)],
        ];
        pen.fill(&pen.path((0.27, 0.74), &tail), SCARF);
        draw_wings(&pen, pose);
        pen.oval((0.50, 0.825), (0.45, 0.27), 0.0, COAT);
        pen.oval((0.525, 0.825), (0.33, 0.215), 0.0, WHITE);
        pen.oval((0.50, 0.70), (0.45, 0.115), -2.0, SCARF);
        pen.oval((0.505, 0.525), (0.51, 0.385), 0.0, COAT);
        draw_face(&pen, pose);
        pen.line((0.36, 0.41), [(0.39, 0.375), (0.44, 0.36), (0.50, 0.36)], 0.018, GLOSS);
    }
}

/// Seen from the side, with both ends up.
fn draw_board(pen: &Pen) {
    let curves = [
        [(0.28, 0.965), (0.72, 0.955), (0.98, 0.825)],
        [(0.86, 1.03), (0.18, 1.045), (0.02, 0.845)],
    ];
    let board = pen.path((0.02, 0.845), &curves);
    pen.fill(&board, BOARD);
    if pen.edge {
        return;
    }
    NSGraphicsContext::saveGraphicsState_class();
    board.addClip();
    for (x, lean) in [(0.21, 14.0), (0.79, -14.0)] {
        pen.oval((x, 0.93), (0.055, 0.30), lean, STRIPE);
    }
    NSGraphicsContext::restoreGraphicsState_class();
    let below = [(0.18, 1.04), (0.86, 1.025), (0.98, 0.825)];
    pen.line((0.02, 0.845), below, 0.010, RIM);
}

fn draw_wings(pen: &Pen, pose: Pose) {
    // Where the left wing is, and how it is turned. The right one mirrors it.
    let (x, y, degrees) = match pose {
        Pose::Sleep => (0.245, 0.80, -16.0),
        // Held out for balance.
        Pose::Ride => (0.185, 0.745, -66.0),
        Pose::Flip => (0.200, 0.70, -100.0),
        Pose::Cheer => (0.195, 0.655, -142.0),
    };
    for (x, degrees) in [(x, degrees), (1.0 - x, -degrees)] {
        pen.oval((x, y), (0.115, 0.255), degrees, COAT);
    }
}

fn draw_face(pen: &Pen, pose: Pose) {
    if pen.edge {
        return;
    }
    pen.oval((0.425, 0.565), (0.215, 0.215), 0.0, (WHITE.0, WHITE.0));
    pen.oval((0.612, 0.570), (0.205, 0.205), 0.0, (WHITE.0, WHITE.0));
    pen.oval((0.520, 0.612), (0.40, 0.175), 0.0, (WHITE.0, WHITE.0));
    pen.oval((0.380, 0.628), (0.078, 0.044), 0.0, BLUSH);
    pen.oval((0.655, 0.634), (0.078, 0.044), 0.0, BLUSH);
    for x in [0.425, 0.615] {
        let y = 0.585;
        // How far the middle of a closed eye is below its ends.
        let bend = match pose {
            Pose::Ride => {
                pen.oval((x, y), (0.052, 0.066), 0.0, (EYE, EYE));
                pen.oval((x + 0.010, y - 0.014), (0.020, 0.022), 0.0, (WHITE.0, WHITE.0));
                continue;
            }
            Pose::Sleep => 0.035,
            Pose::Flip | Pose::Cheer => -0.045,
        };
        let (left, right) = (x - 0.038, x + 0.038);
        let curve = [(left + 0.02, y + bend), (right - 0.02, y + bend), (right, y)];
        pen.line((left, y), curve, 0.017, EYE);
    }
    let beak = [
        [(0.485, 0.590), (0.565, 0.590), (0.565, 0.612)],
        [(0.560, 0.640), (0.535, 0.655), (0.525, 0.655)],
        [(0.515, 0.655), (0.490, 0.640), (0.485, 0.612)],
    ];
    pen.fill(&pen.path((0.485, 0.612), &beak), BEAK);
}

/// How large the splash is, in the height of the penguin.
const SPLASH_SIZE: (f64, f64) = (1.5, 0.45);

/// Water that the board throws up on both sides.
fn draw_splash(all: Rect) {
    let pen = Pen { all, side: all.h / SPLASH_SIZE.1, edge: false };
    let color = |alpha| draw::color(SPLASH).colorWithAlphaComponent(alpha);
    for side in [-1.0, 1.0] {
        let out = |x: f64, y: f64| (0.75 + side * x, y);
        // Where each begins, at its tip, and how it gets thicker on its way down.
        let fins = [
            (0.55, (0.71, 0.215), [(0.60, 0.29), (0.46, 0.36), (0.24, 0.37)], (0.50, 0.46)),
            (0.80, (0.60, 0.245), [(0.50, 0.32), (0.40, 0.36), (0.22, 0.38)], (0.42, 0.45)),
        ];
        for (alpha, tip, down, back) in fins {
            let start = out(tip.0, tip.1);
            let down = down.map(|(x, y)| out(x, y));
            let up = [out(0.34, 0.47), out(back.0, back.1), start];
            color(alpha).setFill();
            pen.path(start, &[down, up]).fill();
        }
        color(0.95).setFill();
        for (x, y, size) in [(0.69, 0.14, 0.036), (0.51, 0.16, 0.030), (0.61, 0.205, 0.050)] {
            let (at, size) = (pen.at(out(x, y)), size * pen.side);
            let drop = Rect::new(at.x - size / 2.0, at.y - size / 2.0, size, size);
            draw::fill(drop, size / 2.0, &color(0.95));
        }
    }
    // One of the drops sparkles.
    let (x, y) = (0.125, 0.065);
    let star: Vec<[(f64, f64); 3]> = [(0.045, 0.0), (0.0, 0.06), (-0.045, 0.0), (0.0, -0.06)]
        .map(|(dx, dy)| [(x, y), (x, y), (x + dx, y + dy)])
        .to_vec();
    color(0.95).setFill();
    pen.path((x, y - 0.06), &star).fill();
}

fn draw_heart(all: Rect) {
    let at = |x: f64, y: f64| NSPoint::new(all.x + x * all.w, all.y + y * all.h);
    let path = NSBezierPath::bezierPath();
    path.moveToPoint(at(0.5, 0.88));
    for side in [-1.0, 1.0] {
        let at = |x: f64, y: f64| at(0.5 + side * x, y);
        path.moveToPoint(at(0.0, 0.88));
        path.curveToPoint_controlPoint1_controlPoint2(
            at(0.38, 0.36),
            at(0.12, 0.74),
            at(0.38, 0.60),
        );
        path.curveToPoint_controlPoint1_controlPoint2(
            at(0.0, 0.30),
            at(0.38, 0.06),
            at(0.08, 0.06),
        );
        path.closePath();
    }
    path.setLineJoinStyle(NSLineJoinStyle::Round);
    path.setLineWidth(0.14 * all.w);
    NSColor::whiteColor().setStroke();
    path.stroke();
    draw::color(rgb(0xff, 0x3b, 0x5c)).setFill();
    path.fill();
}

/// The letter Z, dark and light, so that it shows on any window.
fn draw_snore(all: Rect) {
    let path = NSBezierPath::bezierPath();
    let at = |x: f64, y: f64| NSPoint::new(all.x + x * all.w, all.y + y * all.h);
    path.moveToPoint(at(0.24, 0.22));
    path.lineToPoint(at(0.76, 0.22));
    path.lineToPoint(at(0.24, 0.78));
    path.lineToPoint(at(0.76, 0.78));
    path.setLineJoinStyle(NSLineJoinStyle::Round);
    path.setLineCapStyle(NSLineCapStyle::Round);
    for (color, width) in [(draw::color(COAT.1), 0.36), (NSColor::whiteColor(), 0.15)] {
        color.setStroke();
        path.setLineWidth(width * all.w);
        path.stroke();
    }
}
