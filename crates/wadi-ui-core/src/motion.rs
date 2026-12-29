//! How a value gets to a new one.
//!
//! Every place on the way follows from the time since the start alone, not from the frame before.
//! So a late frame does no harm, and everybody arrives at the same time at 60 and at 120 Hz.

use std::f64::consts::TAU;
use std::time::Duration;

use crate::style::{Color, Insets, Length, Offset};

/// How a property gets to a new value.
///
/// If the value changes again on the way, it goes on from where it is and as fast as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion(Kind);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Jump,
    Over(Duration, Curve),
    Spring {
        response: Duration,
        bounce: f32,
    },
    /// Gets slower and slower, for the time that it takes to stop.
    Coast(Duration),
}

/// How fast a motion is at its start and at its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Curve {
    /// The same all the time.
    Linear,
    /// Slow at the start. For what leaves.
    EaseIn,
    /// Slow at the end. For what appears, and for answers to a click.
    #[default]
    EaseOut,
    /// Slow at both.
    EaseInOut,
}

/// More bounce than this takes too long to end.
const MAX_BOUNCE: f32 = 0.8;

/// After this many times its slowest part, a spring is less than 1/3800 of the way from its end.
/// That is less than a pixel for everything that fits on a screen.
const SETTLED: f64 = 10.7;

/// So many seconds something that coasts would go on if it stayed as fast as it was, and at less than
/// this many pixels from its end it is there.
const COAST: f64 = 0.325;
const ARRIVED: f64 = 0.5;

/// So many seconds after a new end was set, nothing is left of the old speed. Otherwise a slow motion
/// after a quick one would go on the wrong way for long, and far.
const CARRIED: f64 = 0.25;

impl Motion {
    /// No motion: a new value is there at once.
    pub const NONE: Self = Self(Kind::Jump);

    /// Arrives after a fixed time, however far the way is.
    pub const fn over(time: Duration, curve: Curve) -> Self {
        Self(Kind::Over(time, curve))
    }

    /// Moves like something on a spring. It suits what can change on the way, such as a selection
    /// that follows the arrow keys.
    ///
    /// `response` says how quick it is: it is most of the way there after about half of this time.
    /// `bounce` says how far it goes over its end, from 0 for not at all to 0.8. Values outside
    /// become the nearest one inside.
    pub const fn spring(response: Duration, bounce: f32) -> Self {
        // `clamp` would keep NaN.
        let bounce = if bounce > 0.0 { bounce } else { 0.0 };
        let bounce = bounce.min(MAX_BOUNCE);
        Self(Kind::Spring { response, bounce })
    }

    /// How something goes on that nobody pushes any more, and how far. The speed is in pixels for each
    /// second.
    pub(crate) fn coast(speed: f32) -> (Self, f32) {
        let way = speed * COAST as f32;
        let time = COAST * (f64::from(way.abs()) / ARRIVED).max(1.0).ln();
        (Self(Kind::Coast(Duration::from_secs_f64(time))), way)
    }

    /// The time from the start to the end, in seconds.
    fn length(self) -> f64 {
        match self.0 {
            Kind::Jump => 0.0,
            Kind::Over(time, _) | Kind::Coast(time) => time.as_secs_f64(),
            Kind::Spring { response, bounce } => {
                SETTLED / (1.0 - f64::from(bounce)) * response.as_secs_f64() / TAU
            }
        }
    }
}

impl Curve {
    /// How much of the way is behind, and how fast it goes, when a part of the time is over.
    fn at(self, time: f64) -> (f64, f64) {
        let left = 1.0 - time;
        match self {
            Self::Linear => (time, 1.0),
            Self::EaseIn => (time.powi(3), 3.0 * time.powi(2)),
            Self::EaseOut => (1.0 - left.powi(3), 3.0 * left.powi(2)),
            Self::EaseInOut if time < 0.5 => (4.0 * time.powi(3), 12.0 * time.powi(2)),
            Self::EaseInOut => (1.0 - 4.0 * left.powi(3), 12.0 * left.powi(2)),
        }
    }
}

/// The numbers of a value. Those that it does not need are 0.
pub(crate) type Parts = [f32; 4];

/// One value on its way.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moving {
    motion: Motion,
    from: Parts,
    /// For each second. Not 0 if this took over from another run.
    speed: Parts,
    pub(crate) to: Parts,
    /// The time of the frame that shows `from`, or `None` until there is one.
    start: Option<Duration>,
}

/// Where a [`Moving`] is at some time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Moment {
    pub(crate) value: Parts,
    speed: Parts,
    pub(crate) is_over: bool,
}

impl Moving {
    /// Starts at rest. The next frame shows `from`.
    pub(crate) fn new(motion: Motion, from: Parts, to: Parts) -> Self {
        Self {
            motion,
            from,
            speed: [0.0; 4],
            to,
            start: None,
        }
    }

    /// The same, but the frame at `now` shows `from` already.
    pub(crate) fn since(self, now: Duration) -> Self {
        let start = Some(now);
        Self { start, ..self }
    }

    /// Goes somewhere else from where it was at `now`, the time of the last frame. `by` is added to
    /// that place first.
    pub(crate) fn turn(&self, now: Duration, motion: Motion, by: Parts, to: Parts) -> Self {
        let Some(start) = self.start else {
            // Nobody saw it move yet.
            let from = std::array::from_fn(|part| self.from[part] + by[part]);
            return Self {
                from,
                ..Self::new(motion, self.from, to)
            };
        };
        let Moment { value, speed, .. } = self.at(now.max(start));
        Self {
            motion,
            from: std::array::from_fn(|part| value[part] + by[part]),
            speed,
            to,
            start: Some(now),
        }
    }

    /// Where it is in the frame at `now`. The first one starts it.
    pub(crate) fn step(&mut self, now: Duration) -> Moment {
        self.start.get_or_insert(now);
        self.at(now)
    }

    fn at(&self, now: Duration) -> Moment {
        let time = now.saturating_sub(self.start.unwrap_or(now)).as_secs_f64();
        if time >= self.motion.length() {
            return Moment {
                value: self.to,
                speed: [0.0; 4],
                is_over: true,
            };
        }
        let mut moment = Moment {
            value: self.to,
            speed: [0.0; 4],
            is_over: false,
        };
        for part in 0..4 {
            let [from, to, speed] = [self.from, self.to, self.speed].map(|n| f64::from(n[part]));
            let (value, speed) = self.motion.at(time, from, to, speed);
            (moment.value[part], moment.speed[part]) = (value as f32, speed as f32);
        }
        moment
    }
}

impl Motion {
    /// The value and its speed some seconds after the start, and before the end.
    fn at(self, time: f64, from: f64, to: f64, speed: f64) -> (f64, f64) {
        match self.0 {
            Kind::Jump => (to, 0.0),
            Kind::Over(length, curve) => {
                let length = length.as_secs_f64();
                let (part, way) = (time / length, to - from);
                let (done, pace) = curve.at(part);
                let (value, pace) = (from + way * done, way * pace / length);
                let carried = CARRIED.min(length);
                if speed == 0.0 || time >= carried {
                    return (value, pace);
                }
                // Without this it would take the speed of the curve at once. What is added is 0 at
                // both ends, and has no speed at the end.
                let extra = speed - way * curve.at(0.0).1 / length;
                let (part, left) = (time / carried, 1.0 - time / carried);
                let value = value + extra * time * left * left;
                (value, pace + extra * left * (1.0 - 3.0 * part))
            }
            Kind::Coast(_) => {
                let left = (from - to) * (-time / COAST).exp();
                (to + left, -left / COAST)
            }
            Kind::Spring { response, bounce } => {
                // The exact answer for a weight on a spring with friction, so no step is too long.
                let stiffness = TAU / response.as_secs_f64();
                let friction = stiffness * (1.0 - f64::from(bounce));
                let turns = (stiffness * stiffness - friction * friction)
                    .max(0.0)
                    .sqrt();
                let away = from - to;
                let push = speed + friction * away;
                let fade = (-friction * time).exp();
                // `sin(turns * time) / turns`, also where that is 0 / 0.
                let (sin, cos) = (turns * time).sin_cos();
                let swing = if turns > 0.0 { sin / turns } else { time };
                let value = fade * (away * cos + push * swing);
                let pace = fade * (push * cos - away * turns * sin) - friction * value;
                (to + value, pace)
            }
        }
    }
}

mod sealed {
    pub trait Sealed {}
}

/// A type of a property that has something between two values. A [`Length`] only has it between two
/// lengths in pixels, and jumps from and to [`Length::Auto`].
pub trait Animate: sealed::Sealed + Copy + 'static {
    #[doc(hidden)]
    fn parts(self) -> Option<[f32; 4]>;

    #[doc(hidden)]
    fn from_parts(parts: [f32; 4]) -> Self;
}

macro_rules! animate {
    ($($type:ty: $value:ident => $parts:expr, $from:ident => $made:expr;)*) => {$(
        impl sealed::Sealed for $type {}
        impl Animate for $type {
            fn parts(self) -> Option<Parts> {
                let $value = self;
                $parts
            }

            fn from_parts($from: Parts) -> Self {
                $made
            }
        }
    )*};
}

animate! {
    f32: value => Some([value, 0.0, 0.0, 0.0]), parts => parts[0];
    Offset: value => Some([value.x, value.y, 0.0, 0.0]), parts => Offset::new(parts[0], parts[1]);
    Length: value => match value {
        Length::Auto => None,
        Length::Px(value) => Some([value, 0.0, 0.0, 0.0]),
    }, parts => Length::Px(parts[0]);
    Insets: value => Some([value.top, value.right, value.bottom, value.left]), parts => Insets {
        top: parts[0],
        right: parts[1],
        bottom: parts[2],
        left: parts[3],
    };
    // With alpha multiplied into the others. Otherwise something red that fades in from
    // `Color::TRANSPARENT` would be dark on the way.
    Color: value => {
        let alpha = f32::from(value.a);
        let part = |part| f32::from(part) * alpha / 255.0;
        Some([part(value.r), part(value.g), part(value.b), alpha])
    }, parts => {
        let alpha = parts[3].clamp(0.0, 255.0);
        // Below this no pixel shows it.
        let part = |part: f32| if alpha < 0.5 { 0 } else { (part * 255.0 / alpha).round() as u8 };
        Color::rgba(part(parts[0]), part(parts[1]), part(parts[2]), alpha.round() as u8)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Duration = Duration::from_secs(3);
    const TIME: Duration = Duration::from_millis(300);

    fn all() -> Vec<Motion> {
        let curves = [
            Curve::Linear,
            Curve::EaseIn,
            Curve::EaseOut,
            Curve::EaseInOut,
        ];
        let springs = [0.0, 1e-7, 0.01, 0.3, 0.8].map(|bounce| Motion::spring(TIME, bounce));
        let curves = curves.map(|curve| Motion::over(TIME, curve));
        curves.into_iter().chain(springs).collect()
    }

    fn one(value: f32) -> Parts {
        [value, 0.0, 0.0, 0.0]
    }

    fn after(ms: f64) -> Duration {
        START + Duration::from_secs_f64(ms / 1000.0)
    }

    #[test]
    fn the_speed_is_that_of_the_value() {
        for motion in all() {
            for speed in [0.0, 900.0, -2500.0] {
                let mut run = Moving::new(motion, one(10.0), one(250.0)).since(START);
                run.speed = one(speed);
                for ms in [0.5, 20.0, 77.0, 149.0, 151.0, 280.0] {
                    let [before, here, later] = [-0.1, 0.0, 0.1].map(|by| run.at(after(ms + by)));
                    let slope = (later.value[0] - before.value[0]) / 0.0002;
                    let is = here.speed[0];
                    let near = 5.0 + slope.abs() * 0.01;
                    assert!(
                        (is - slope).abs() < near,
                        "{motion:?} {speed} {ms}: {is} {slope}"
                    );
                }
            }
        }
    }

    #[test]
    fn it_goes_from_start_to_end_and_then_is_over() {
        for motion in all() {
            let mut run = Moving::new(motion, one(10.0), one(250.0));
            let first = run.step(START);
            assert_eq!((first.value, first.is_over), (one(10.0), false));
            let end = START + Duration::from_secs_f64(motion.length());
            let last = run.step(end - Duration::from_micros(10));
            assert!(!last.is_over);
            // Less than a pixel is left, so nobody sees it arrive.
            assert!((last.value[0] - 250.0).abs() < 0.1, "{motion:?}: {last:?}");
            for late in [Duration::ZERO, TIME, Duration::from_secs(1 << 40)] {
                let over = run.step(end + late + Duration::from_micros(1));
                assert_eq!((over.value, over.is_over), (one(250.0), true));
            }
        }
    }

    #[test]
    fn a_turn_keeps_the_place_and_the_speed() {
        for first in all() {
            for second in all() {
                for ms in [1.0, 60.0, 140.0, 250.0] {
                    let run = Moving::new(first, one(0.0), one(900.0)).since(START);
                    let before = run.at(after(ms));
                    let turned = run.turn(after(ms), second, one(0.0), one(-40.0));
                    let here = turned.at(after(ms));
                    let same = |a: Parts, b: Parts| (a[0] - b[0]).abs() <= 0.01 + b[0].abs() * 1e-4;
                    assert!(same(here.value, before.value), "{first:?} {second:?}");
                    assert!(same(here.speed, before.speed), "{first:?} {second:?}");
                    let moved = run.turn(after(ms), second, one(30.0), one(-40.0));
                    let there = moved.at(after(ms));
                    assert!(same(there.value, one(before.value[0] + 30.0)));
                    assert!(same(there.speed, before.speed));
                }
            }
        }
    }

    #[test]
    fn only_a_spring_with_bounce_goes_over_its_end() {
        let most = |motion: Motion| {
            let run = Moving::new(motion, one(0.0), one(1.0)).since(START);
            let values = (0..3000).map(|ms| run.at(after(ms.into())).value[0]);
            values.fold(0.0, f32::max)
        };
        for motion in all() {
            let bounces = matches!(motion.0, Kind::Spring { bounce, .. } if bounce > 0.1);
            assert_eq!(most(motion) > 1.0001, bounces, "{motion:?}");
        }
        assert_eq!(Motion::spring(TIME, f32::NAN), Motion::spring(TIME, 0.0));
        assert_eq!(Motion::spring(TIME, 7.0), Motion::spring(TIME, 0.8));
    }

    #[test]
    fn times_without_a_length_are_over_at_once() {
        for motion in [
            Motion::NONE,
            Motion::over(Duration::ZERO, Curve::Linear),
            Motion::spring(Duration::ZERO, 0.5),
        ] {
            let mut run = Moving::new(motion, one(0.0), one(1.0));
            assert_eq!(run.step(START).value, one(1.0));
            assert!(run.step(START).is_over);
        }
        // Nor does the clock have to be right.
        let mut run = Moving::new(Motion::over(TIME, Curve::Linear), one(0.0), one(1.0));
        run.step(START);
        assert_eq!(run.step(Duration::ZERO).value, one(0.0));
    }

    #[test]
    fn colours_keep_their_hue_while_they_fade() {
        let red = Color::rgb(200, 20, 0);
        let [clear, full] = [Color::TRANSPARENT, red].map(|color| color.parts().unwrap());
        let half = std::array::from_fn(|part| (clear[part] + full[part]) / 2.0);
        assert_eq!(Color::from_parts(half), Color::rgba(200, 20, 0, 128));
        for color in [red, Color::rgba(3, 90, 255, 77), Color::rgba(255, 1, 1, 1)] {
            assert_eq!(Color::from_parts(color.parts().unwrap()), color);
        }
        // A spring goes too far.
        let over = Color::from_parts([300.0, -9.0, 0.0, 280.0]);
        assert_eq!(over, Color::rgb(255, 0, 0));
    }
}
