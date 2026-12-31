//! The penguin that surfs on the magnified icons, and the water that he does it on.
//!
//! He follows the pointer a little late, so he rides the side of the wave that
//! it makes. Everything here is about where he is and what he does; `ui/penguin.rs`
//! draws him.

use crate::geometry::Rect;

/// He turns to a backflip above this speed of the pointer, in buttons per second.
const FAST: f64 = 14.0;
/// Below this speed he does not turn around, as the hand may just tremble.
const TURNS: f64 = 1.5;
/// How long a backflip takes, and how long he then stays on the board at least.
const FLIP_TIME: f64 = 0.65;
const FLIP_REST: f64 = 0.35;
/// How high he jumps for it, in his own height.
const FLIP_HEIGHT: f64 = 0.45;
const CHEER_TIME: f64 = 1.8;
/// He goes to the middle of the icon when the pointer has not moved for this long.
const SETTLES: f64 = 0.25;
/// And falls asleep after this long.
const SLEEPS: f64 = 1.5;
/// After so many seconds of sleep nothing moves any more, to save energy. Whole
/// breaths, so that he always stops with the same picture.
const BREATH: f64 = 2.0;
const STIRS: f64 = 3.0 * BREATH;
/// How many letters rise from him while he sleeps.
pub const SNORES: usize = 3;

/// What he needs above the wave, in his own height, so that a backflip fits.
pub const HEADROOM: f64 = STANDING + FLIP_HEIGHT;
/// The same while he does not jump.
pub const STANDING: f64 = 1.0 + SHALLOW + CREST + RIPPLE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    Ride,
    Flip,
    Cheer,
    Sleep,
}

/// All times are in seconds.
#[derive(Clone, Copy, Debug)]
pub struct Surfer {
    /// Where he is along the bar.
    pub x: f64,
    pointer: f64,
    /// Of the pointer, in buttons per second. Smoothed, as it moves in steps.
    speed: f64,
    faces_left: bool,
    clock: f64,
    /// Since the pointer moved, or he was woken.
    still: f64,
    /// Since the last backflip began.
    flip: f64,
    /// Since an app was clicked.
    cheer: f64,
    /// How rough the water is, from 0 to 1.
    swell: f64,
    /// How far the water has moved. It stops when it is calm.
    flow: f64,
}

/// What he looks like at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub pose: Pose,
    pub faces_left: bool,
    /// In degrees, clockwise.
    pub turn: f64,
    /// How far he is above the wave, in his own height.
    pub lift: f64,
    /// How much the slope of the wave tilts him, from 0 to 1.
    pub slope: f64,
    /// How far a heart has risen, from 0 to 1.
    pub heart: Option<f64>,
    /// The same for the letters while he sleeps.
    pub snores: [Option<f64>; SNORES],
    /// How much water his board throws up, from 0 to 1.
    pub splash: f64,
}

impl Surfer {
    pub fn new(x: f64) -> Self {
        Self {
            x,
            pointer: x,
            speed: 0.0,
            faces_left: false,
            clock: 0.0,
            still: 0.0,
            flip: f64::INFINITY,
            cheer: f64::INFINITY,
            swell: 0.0,
            flow: 0.0,
        }
    }

    /// Lets time pass with the pointer at `pointer`. `perch` is the middle of the
    /// icon there, and `button` the width of one at rest. Returns whether he keeps
    /// moving if the pointer does not.
    pub fn pass(&mut self, seconds: f64, pointer: f64, perch: f64, button: f64) -> bool {
        if seconds <= 0.0 {
            return true;
        }
        // How much of a gap closes in this time.
        let share = |rate: f64| 1.0 - (-seconds * rate).exp();
        let moved = pointer - self.pointer;
        self.pointer = pointer;
        self.speed += (moved / button / seconds - self.speed) * share(16.0);
        self.clock += seconds;
        self.flip += seconds;
        self.cheer += seconds;
        self.still = if moved == 0.0 { self.still + seconds } else { 0.0 };
        if !self.is_flipping() {
            if self.speed.abs() > TURNS {
                self.faces_left = self.speed < 0.0;
            }
            if self.speed.abs() > FAST && self.flip > FLIP_TIME + FLIP_REST {
                self.flip = 0.0;
            }
        }
        let splash = self.cheer < 0.3 || (FLIP_TIME..FLIP_TIME + 0.3).contains(&self.flip);
        let rough = if splash {
            1.0
        } else if self.still < SLEEPS {
            0.35 + 0.65 * (self.speed.abs() / FAST).min(1.0)
        } else {
            0.0
        };
        // It rises faster than it calms down, but is calm before he stops moving.
        self.swell += (rough - self.swell) * share(if rough > self.swell { 6.0 } else { 1.5 });
        if rough == 0.0 && self.swell < 0.005 {
            self.swell = 0.0;
        }
        self.flow += seconds * self.swell;
        let goal = if self.still < SETTLES { pointer } else { perch };
        self.x += (goal - self.x) * share(12.0);
        let there = (goal - self.x).abs() < 0.2;
        if there && self.still >= SETTLES {
            self.x = goal;
        }
        !there || self.still < SLEEPS + STIRS
    }

    /// An app was clicked.
    pub fn celebrate(&mut self) {
        self.cheer = 0.0;
        self.still = 0.0;
    }

    fn is_flipping(&self) -> bool {
        self.flip < FLIP_TIME
    }

    pub fn look(&self) -> Look {
        let ahead = if self.faces_left { -1.0 } else { 1.0 };
        let heart = Some(self.cheer / CHEER_TIME).filter(|t| *t < 1.0);
        let still = Look {
            pose: Pose::Ride,
            faces_left: self.faces_left,
            turn: 0.0,
            lift: 0.0,
            // The top of an icon is flat.
            slope: (1.0 - self.still / SETTLES).clamp(0.0, 1.0),
            heart,
            snores: [None; SNORES],
            splash: 0.6 + 0.4 * self.swell,
        };
        if self.is_flipping() {
            let t = self.flip / FLIP_TIME;
            let turned = ease(t);
            return Look {
                pose: Pose::Flip,
                // Backwards is against the way he faces.
                turn: -ahead * 360.0 * turned,
                lift: FLIP_HEIGHT * hop(t),
                slope: 0.0,
                // The board is not in the water.
                splash: still.splash * (1.0 - 2.0 * hop(t)).max(0.0),
                ..still
            };
        }
        if heart.is_some() {
            let lift = 0.14 * hop((self.cheer / CHEER_TIME * 5.0).fract());
            return Look { pose: Pose::Cheer, lift, ..still };
        }
        if self.still >= SLEEPS {
            let breaths = (self.still - SLEEPS).min(STIRS) / BREATH;
            // One after the other.
            let snores = std::array::from_fn(|i| {
                Some(breaths - i as f64 / SNORES as f64).filter(|t| *t >= 0.0).map(f64::fract)
            });
            return Look { pose: Pose::Sleep, snores, ..still };
        }
        // He sways, and leans back when it gets faster.
        let sway = 5.0 * (self.clock * 3.5).sin();
        let lean = -ahead * 12.0 * (self.speed.abs() / FAST).min(1.0);
        Look { turn: sway + lean, ..still }
    }
}

/// How high a jump is at `t` from 0 to 1.
fn hop(t: f64) -> f64 {
    4.0 * t * (1.0 - t)
}

/// How deep the water on the icons is, in the height of the penguin.
const SHALLOW: f64 = 0.05;
/// How much deeper it is below him. The wave that he rides goes along with him.
const CREST: f64 = 0.16;
/// How far that wave reaches to each side.
const REACH: f64 = 2.0;
/// How high the highest ripples are.
const RIPPLE: f64 = 0.03;
/// How far down the water shows between the icons.
const FADES: f64 = 0.30;

/// The line through these points.
pub type Line = Vec<(f64, f64)>;

/// The water on top of the icons. It makes the same wave as they do, and y points
/// down. At both ends of the row it falls behind the last icon.
pub struct Water {
    /// The middles of the upper edges of the icons, from left to right.
    tops: Line,
    ends: (f64, f64),
    /// The height of the penguin, and where he is.
    size: f64,
    middle: f64,
    swell: f64,
    flow: f64,
}

impl Water {
    /// There is no water without icons.
    pub fn new(icons: &[Rect], size: f64, surfer: &Surfer) -> Option<Self> {
        // Its ends stay clear of the round corners and the empty space of the icons.
        const COVER: f64 = 0.14;
        let (first, last) = (icons.first()?, icons.last()?);
        Some(Self {
            tops: icons.iter().map(|icon| (icon.center().0, icon.y)).collect(),
            ends: (first.x + COVER * first.w, last.right() - COVER * last.w),
            size,
            middle: surfer.x,
            swell: surfer.swell,
            flow: surfer.flow,
        })
    }

    /// What it lies on: flat on the icons, and steep between them.
    fn ground(&self, x: f64) -> f64 {
        let (first, last) = (self.tops[0], self.tops[self.tops.len() - 1]);
        if x <= first.0 {
            return first.1;
        }
        let next = self.tops.windows(2).find(|pair| x < pair[1].0);
        next.map_or(last.1, |pair| {
            let (a, b) = (pair[0], pair[1]);
            a.1 + (b.1 - a.1) * ease((x - a.0) / (b.0 - a.0))
        })
    }

    /// From 0 at the ends of the row to 1.
    fn shore(&self, x: f64) -> f64 {
        let inside = (x - self.ends.0).min(self.ends.1 - x);
        ease((inside / (self.size * 0.25)).clamp(0.0, 1.0))
    }

    /// How close a place is to the penguin, from 0 to 1.
    fn near(&self, x: f64) -> f64 {
        let away = ((x - self.middle).abs() / (REACH * self.size)).min(1.0);
        1.0 - ease(away)
    }

    /// Two trains of ripples that cross, from -1 to 1. `phase` tells lines apart.
    fn ripple(&self, x: f64, phase: f64) -> f64 {
        let (x, t) = (x / self.size, self.flow);
        let ripples =
            0.6 * (x * 6.3 - t * 5.0 + phase).sin() + 0.4 * (x * 11.0 + t * 3.4 + phase).sin();
        ripples * self.swell
    }

    /// A line `above` the surface at rest.
    fn line(&self, x: f64, above: f64, phase: f64) -> f64 {
        let crest = CREST * (0.75 + 0.25 * self.swell) * self.near(x);
        let height = SHALLOW + crest + above + RIPPLE * self.ripple(x, phase);
        let shore = self.shore(x);
        self.ground(x) + self.size * (FADES * (1.0 - shore) - height * shore)
    }

    /// Where something floats.
    pub fn surface(&self, x: f64) -> f64 {
        self.line(x, 0.0, 0.0)
    }

    /// How steep the surface is, in degrees, clockwise. `reach` is half the length
    /// of what floats on it.
    pub fn slope(&self, x: f64, reach: f64) -> f64 {
        let rise = self.surface(x + reach) - self.surface(x - reach);
        rise.atan2(2.0 * reach).to_degrees()
    }

    /// Close enough to each other that a line through them looks round.
    fn places(&self) -> impl DoubleEndedIterator<Item = f64> + use<> {
        const STEP: f64 = 4.0;
        let (left, right) = self.ends;
        let count = ((right - left) / STEP).ceil().max(1.0) as usize;
        (0..=count).map(move |i| left + (right - left) * i as f64 / count as f64)
    }

    /// The line of foam on the surface.
    pub fn foam(&self) -> Line {
        self.places().map(|x| (x, self.surface(x))).collect()
    }

    /// The outline of the light that shines through the water above the foam. There
    /// is more of it beside the penguin than below him.
    pub fn shine(&self) -> Line {
        let above = |x: f64| {
            let beside = 1.0 - ((x - self.middle).abs() / self.size - 1.1).abs().min(1.0);
            (x, self.line(x, 0.04 + 0.05 * ease(beside), 1.3))
        };
        self.foam().into_iter().chain(self.places().rev().map(above)).collect()
    }

    /// The outline of all the water.
    pub fn body(&self) -> Line {
        let bottom = self.bottom();
        let mut body = self.foam();
        body.extend([(self.ends.1, bottom), (self.ends.0, bottom)]);
        body
    }

    /// The lowest of the upper edges of the icons, and how far down the water shows.
    pub fn level(&self) -> f64 {
        self.tops.iter().map(|top| top.1).fold(f64::MIN, f64::max)
    }

    pub fn bottom(&self) -> f64 {
        self.level() + FADES * self.size
    }

    /// The middles and sizes of the bubbles below the penguin. They stay behind when
    /// he moves on, until the water is calm.
    pub fn bubbles(&self) -> Vec<(f64, f64, f64)> {
        const COUNT: usize = 16;
        const SPAN: f64 = 2.6;
        let place = |i: usize| {
            // Spreads them without a pattern that the eye can see.
            let part = |k: f64| (i as f64 * k + 0.37).fract();
            let along = (part(0.618) + self.flow * (0.03 + 0.04 * part(0.27))).fract();
            let x = self.middle + self.size * SPAN * (along - 0.5);
            let deep = 0.045 + 0.10 * part(0.755) * self.near(x);
            let edge = (along * 8.0).min((1.0 - along) * 8.0).min(1.0);
            let size = self.size * (0.013 + 0.017 * part(0.43)) * edge * self.shore(x);
            (x, self.surface(x) + self.size * deep, size)
        };
        let (left, right) = self.ends;
        (0..COUNT).map(place).filter(|b| b.0 > left && b.0 < right && b.2 > 0.0).collect()
    }
}

/// From 0 to 1, slow at both ends.
fn ease(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f64 = 0.016;
    const BUTTON: f64 = 44.0;

    /// Moves the pointer at a speed in buttons per second, and returns the poses
    /// on the way.
    fn moves(surfer: &mut Surfer, speed: f64, seconds: f64) -> Vec<Look> {
        let mut looks = vec![];
        for _ in 0..(seconds / FRAME).round() as usize {
            let pointer = surfer.pointer + speed * BUTTON * FRAME;
            surfer.pass(FRAME, pointer, pointer, BUTTON);
            looks.push(surfer.look());
        }
        looks
    }

    #[test]
    fn he_balances_while_the_pointer_moves_slowly() {
        let mut surfer = Surfer::new(100.0);
        let looks = moves(&mut surfer, 5.0, 3.0);
        assert!(looks.iter().all(|l| l.pose == Pose::Ride && l.turn.abs() < 20.0));
        assert!(surfer.x < surfer.pointer, "he is on the side of the wave");
        assert!(surfer.pointer - surfer.x < BUTTON);
    }

    #[test]
    fn a_fast_move_makes_him_do_one_whole_backflip() {
        let mut surfer = Surfer::new(100.0);
        let mut looks = moves(&mut surfer, 30.0, 0.2);
        looks.extend(moves(&mut surfer, 2.0, 1.5));
        let flips: Vec<&Look> = looks.iter().filter(|l| l.pose == Pose::Flip).collect();
        let time = flips.len() as f64 * FRAME;
        assert!((time - FLIP_TIME).abs() < 2.0 * FRAME, "only one, which took {time}");
        assert!(flips.windows(2).all(|l| l[1].turn < l[0].turn), "his head goes back");
        assert!(flips.last().unwrap().turn < -355.0);
        assert!(flips.iter().all(|l| l.lift + 1.0 <= HEADROOM));
        assert_eq!(looks.last().unwrap().pose, Pose::Ride);
    }

    #[test]
    fn he_faces_where_he_goes_and_flips_the_other_way() {
        let mut surfer = Surfer::new(5000.0);
        assert!(moves(&mut surfer, -5.0, 0.5).last().unwrap().faces_left);
        let looks = moves(&mut surfer, -30.0, 0.3);
        assert!(looks.last().unwrap().turn > 0.0);
        moves(&mut surfer, -0.5, 3.0);
        assert!(moves(&mut surfer, 0.5, 1.0).last().unwrap().faces_left, "too slow to turn");
    }

    #[test]
    fn a_click_brings_a_heart_and_wakes_him() {
        let mut surfer = Surfer::new(100.0);
        moves(&mut surfer, 0.0, 3.0);
        assert_eq!(surfer.look().pose, Pose::Sleep);
        surfer.celebrate();
        let looks = moves(&mut surfer, 0.0, CHEER_TIME - 0.1);
        assert!(looks.iter().all(|l| l.pose == Pose::Cheer && l.heart.is_some()));
        let after = moves(&mut surfer, 0.0, 3.0);
        assert_eq!(after.last().unwrap().heart, None);
        assert_eq!(after.last().unwrap().pose, Pose::Sleep);
    }

    #[test]
    fn he_falls_asleep_on_the_icon_and_then_nothing_moves() {
        let mut surfer = Surfer::new(100.0);
        moves(&mut surfer, 5.0, 1.0);
        let (pointer, perch) = (surfer.pointer, surfer.pointer + 15.0);
        let mut time = 0.0;
        while surfer.pass(FRAME, pointer, perch, BUTTON) {
            time += FRAME;
            assert!(time < 10.0, "the animation has to end");
        }
        assert_eq!((surfer.x, surfer.look().pose), (perch, Pose::Sleep));
        assert_eq!(surfer.look().slope, 0.0);
        let look = surfer.look();
        assert!(!surfer.pass(FRAME, pointer, perch, BUTTON));
        assert_eq!(surfer.look(), look);
        assert!(look.snores.iter().flatten().any(|t| (0.2..0.8).contains(t)), "still to be seen");
        surfer.pass(FRAME, pointer + 1.0, perch, BUTTON);
        assert_eq!(surfer.look().pose, Pose::Ride, "awake again");
    }

    #[test]
    fn he_moves_on_if_his_icon_does() {
        let mut surfer = Surfer::new(100.0);
        while surfer.pass(FRAME, 100.0, 100.0, BUTTON) {}
        assert!(surfer.pass(FRAME, 100.0, 140.0, BUTTON));
    }

    fn water(surfer: &Surfer) -> Water {
        let icon = |x: f64, y: f64| Rect::new(x - 20.0, y, 40.0, 40.0);
        let icons = [icon(0.0, 60.0), icon(50.0, 60.0), icon(100.0, 40.0), icon(150.0, 60.0)];
        Water::new(&icons, 40.0, surfer).unwrap()
    }

    #[test]
    fn calm_water_covers_the_icons_and_rises_to_the_pointer() {
        let mut calm = Surfer::new(100.0);
        while calm.pass(FRAME, 100.0, 100.0, BUTTON) {}
        let water = water(&calm);
        assert!((water.surface(100.0) - (40.0 - 40.0 * (SHALLOW + 0.75 * CREST))).abs() < 1e-9);
        assert!((water.surface(0.0) - (60.0 - 40.0 * SHALLOW)).abs() < 1e-9, "far from him");
        assert!(water.slope(100.0, 12.0).abs() < 1e-9);
        assert!(water.slope(75.0, 12.0) < 0.0, "a board points up to the right");
        assert!(water.slope(125.0, 12.0) > 0.0);
        assert!(Water::new(&[], 40.0, &calm).is_none());
    }

    #[test]
    fn water_stays_within_the_row_and_falls_behind_its_ends() {
        let mut surfer = Surfer::new(0.0);
        moves(&mut surfer, 10.0, 0.5);
        let water = water(&surfer);
        for line in [water.foam(), water.shine(), water.body()] {
            assert!(line.iter().all(|p| (-15.0..=165.0).contains(&p.0) && p.1 <= water.bottom()));
        }
        assert_eq!(water.foam().first().map(|p| p.1), Some(water.bottom()));
        assert!(!water.bubbles().is_empty());
        for (x, y, _) in water.bubbles() {
            assert!((-15.0..=165.0).contains(&x) && y > water.surface(x));
        }
    }

    #[test]
    fn faster_moves_make_higher_ripples_and_sleep_calms_them() {
        let mut surfer = Surfer::new(100.0);
        moves(&mut surfer, 3.0, 1.0);
        let slow = surfer.swell;
        moves(&mut surfer, 30.0, 1.0);
        assert!(slow > 0.2 && surfer.swell > 1.5 * slow && surfer.swell <= 1.0);
        moves(&mut surfer, 0.0, 9.0);
        assert_eq!(surfer.swell, 0.0);
    }
}
