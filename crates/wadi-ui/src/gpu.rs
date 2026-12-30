//! When the GPU draws, and how long it stays.
//!
//! It only saves energy while pictures move, see `docs/ui-model.md`. It starts on a thread of its own,
//! because that takes longer than a frame. Until then, and after any failure, the CPU draws.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use wadi_ui_core::{Areas, Frame, Shape};
use wadi_ui_render::{GpuError, GpuPainter, PixelOrder};

use crate::messages::Waker;

/// So many physical pixels of moving pictures are worth the GPU. At 600x400 it saves almost nothing, at
/// 900x600 it saves power and most of the time of the processor.
const LARGE: u64 = 400_000;
/// So long they have to move. Most transitions are over by then.
const LASTING: Duration = Duration::from_millis(250);
/// A longer break between two frames ends a motion.
const BREAK: Duration = Duration::from_millis(100);
/// So long a window stays on the GPU without such pictures. This keeps it from going back and forth,
/// because each change draws the whole window once.
const PATIENCE: Duration = Duration::from_millis(500);
/// So long the GPU stays after its last frame, unless the application says something else.
const KEPT: Duration = Duration::from_secs(5);

/// When a window is drawn on the GPU, see [`Window::use_gpu`](crate::Window::use_gpu).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum UseGpu {
    /// While large pictures are scaled, turned or moved for some time. Only then it saves energy.
    #[default]
    WhenNeeded,
    /// Never.
    Never,
    /// For every frame. The GPU then stays as long as the window is open.
    Always,
}

/// Decides for one window. The clock belongs to the caller.
#[derive(Debug, Default)]
pub(crate) struct Policy {
    /// When the motion began that goes on now.
    since: Duration,
    /// The last frame with enough moving pictures.
    seen: Option<Duration>,
    on_gpu: bool,
}

impl Policy {
    /// Whether this frame belongs on the GPU. `moving` is the number of its pixels that are moving
    /// pictures. If the application announced them, they do not have to last.
    pub(crate) fn wants_gpu(&mut self, now: Duration, moving: u64, is_announced: bool) -> bool {
        let pause = self.seen.map(|seen| now.saturating_sub(seen));
        // Nobody asks while a window rests, so what was true before a rest may be long over.
        self.on_gpu &= pause.is_some_and(|pause| pause <= PATIENCE);
        // One that hardly changes its size must not cross a single limit all the time.
        let enough = if self.on_gpu { LARGE / 2 } else { LARGE };
        if moving >= enough {
            if pause.is_none_or(|pause| pause > BREAK) {
                self.since = now;
            }
            self.seen = Some(now);
            let lasts = is_announced || now.saturating_sub(self.since) >= LASTING;
            self.on_gpu |= lasts;
        }
        self.on_gpu
    }
}

/// How many pixels a frame draws again of pictures that are scaled, turned or on their way.
fn moving_pixels(frame: &Frame<'_>) -> u64 {
    let areas = frame.changed.as_slice();
    let is_moving = |shape: &Shape| matches!(shape, Shape::Image { .. });
    let pictures = frame.commands.iter();
    let pictures = pictures.filter(|c| c.transform.is_some() && is_moving(&c.shape));
    let changed = pictures.flat_map(|c| areas.iter().map(|area| area.intersect(c.bounds).pixels()));
    // They can cover each other.
    let all = areas.iter().map(|area| area.pixels()).sum();
    changed.sum::<u64>().min(all)
}

/// What a window remembers.
#[derive(Debug, Default)]
pub(crate) struct Choice {
    pub(crate) wish: UseGpu,
    policy: Policy,
    /// Whether the GPU drew the last frame.
    was_on_gpu: bool,
    /// Frames that the GPU drew.
    pub(crate) frames: u64,
}

/// The GPU of an application. All windows share it.
#[derive(Debug)]
pub(crate) struct Gpu {
    state: State,
    kept: Duration,
    /// The last frame, or when the application announced one.
    used_at: Duration,
    announced_at: Option<Duration>,
    /// By painters that are gone.
    painted_pixels: u64,
}

#[derive(Debug, Default)]
enum State {
    #[default]
    Off,
    Starting(Starting),
    // Much larger than the others.
    Ready(Box<GpuPainter>),
    /// It is not tried again, because it would fail again.
    Failed(GpuError),
}

/// The thread that starts it.
#[derive(Debug)]
struct Starting {
    result: Receiver<Result<GpuPainter, GpuError>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Starting {
    /// If the application ends while a driver still starts, the driver can crash.
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Default for Gpu {
    fn default() -> Self {
        Self {
            state: State::Off,
            kept: KEPT,
            used_at: Duration::ZERO,
            announced_at: None,
            painted_pixels: 0,
        }
    }
}

impl Gpu {
    pub(crate) fn painted_pixels(&self) -> u64 {
        match &self.state {
            State::Ready(painter) => self.painted_pixels + painter.painted_pixels(),
            _ => self.painted_pixels,
        }
    }

    pub(crate) fn is_ready(&self) -> bool {
        matches!(self.state, State::Ready(_))
    }

    /// How long it stays after its last frame. It must not go between two frames, or it would start again
    /// for each of them.
    pub(crate) fn keep(&mut self, kept: Duration) {
        self.kept = kept.max(BREAK);
    }

    /// Starts it, because pictures move soon.
    pub(crate) fn announce(&mut self, now: Duration, waker: Option<Arc<Waker>>) {
        // The CPU still draws the first frames if it does not run yet.
        self.used_at = self.used_at.max(now);
        self.announced_at = Some(now);
        self.start(waker);
    }

    fn start(&mut self, waker: Option<Arc<Waker>>) {
        // Without a waker nobody would notice that it is there.
        let (State::Off, Some(waker)) = (&self.state, waker) else {
            return;
        };
        let (sender, result) = channel();
        let start = move || {
            // If nobody waits any more, it goes away at once.
            let _ = sender.send(GpuPainter::open());
            waker.wake();
        };
        let thread = std::thread::Builder::new().name("wadi-ui-gpu".to_owned());
        // Without another thread the CPU just goes on.
        if let Ok(thread) = thread.spawn(start) {
            let thread = Some(thread);
            self.state = State::Starting(Starting { result, thread });
        }
    }

    /// Starts it here and now, for a backend without a loop.
    pub(crate) fn start_now(&mut self) -> Result<(), GpuError> {
        if !self.is_ready() {
            if let State::Failed(why) = &self.state {
                return Err(why.clone());
            }
            self.state = State::Ready(Box::new(GpuPainter::open()?));
        }
        Ok(())
    }

    /// Takes it from its thread as soon as it is there.
    pub(crate) fn receive(&mut self, now: Duration) {
        if let State::Starting(starting) = &self.state {
            match starting.result.try_recv() {
                Ok(Ok(painter)) => {
                    self.used_at = now;
                    self.state = State::Ready(Box::new(painter));
                }
                Ok(Err(why)) => self.fail(why),
                Err(_) => {}
            }
        }
    }

    fn fail(&mut self, why: GpuError) {
        eprintln!("wadi-ui: the processor draws everything, because the GPU failed: {why}");
        self.painted_pixels = self.painted_pixels();
        self.state = State::Failed(why);
    }

    /// When it goes away, if nothing uses it until then.
    pub(crate) fn release_at(&self) -> Option<Duration> {
        self.is_ready()
            .then(|| self.used_at.saturating_add(self.kept))
    }

    /// Lets it go. The next motion starts it again.
    pub(crate) fn release(&mut self) {
        if self.is_ready() {
            self.painted_pixels = self.painted_pixels();
            self.state = State::Off;
        }
    }

    /// Chooses the painter for a frame. Returns whether it is the GPU, and whether the other one drew
    /// the frame before. Then all of the window has to be drawn, because their pixels differ a little.
    pub(crate) fn choose(
        &mut self,
        choice: &mut Choice,
        frame: &Frame<'_>,
        now: Duration,
        waker: impl FnOnce() -> Option<Arc<Waker>>,
    ) -> (bool, bool) {
        let announced = self.announced_at;
        let is_announced = announced.is_some_and(|at| now.saturating_sub(at) <= self.kept);
        let is_wanted = match choice.wish {
            UseGpu::Never => false,
            UseGpu::Always => true,
            UseGpu::WhenNeeded => choice
                .policy
                .wants_gpu(now, moving_pixels(frame), is_announced),
        };
        if is_wanted && matches!(self.state, State::Off) {
            self.start(waker());
        }
        let on_gpu = match &self.state {
            State::Ready(painter) => is_wanted && painter.fits(frame),
            _ => false,
        };
        if on_gpu {
            self.used_at = now;
        }
        let is_other = std::mem::replace(&mut choice.was_on_gpu, on_gpu) != on_gpu;
        (on_gpu, is_other)
    }

    /// Draws, unless it fails. Then the next frame is for the CPU.
    pub(crate) fn paint(
        &mut self,
        frame: &Frame<'_>,
        areas: &Areas,
        order: PixelOrder,
        pixels: &mut [u8],
    ) -> bool {
        let State::Ready(painter) = &mut self.state else {
            return false;
        };
        match painter.paint(frame, areas, order, pixels) {
            Ok(()) => true,
            Err(why) => {
                self.fail(why);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs frames at 60 per second. Returns when the window came to the GPU, and when it left.
    fn changes(is_announced: bool, moving: impl Fn(u64) -> u64) -> Vec<(u64, bool)> {
        let mut policy = Policy::default();
        let mut was = false;
        let mut changes = Vec::new();
        for frame in 0..600 {
            let now = Duration::from_micros(frame * 16_667);
            let is = policy.wants_gpu(now, moving(frame), is_announced);
            if is != was {
                changes.push((frame, is));
                was = is;
            }
        }
        changes
    }

    #[test]
    fn only_a_long_motion_of_large_pictures_needs_the_gpu() {
        assert_eq!(changes(false, |_| LARGE), [(15, true)]);
        assert_eq!(changes(false, |_| LARGE - 1), []);
        assert_eq!(changes(false, |frame| LARGE * u64::from(frame < 15)), []);
        // Half a second after it ended.
        let motion = |frame| LARGE * u64::from(frame < 100);
        assert_eq!(changes(false, motion), [(15, true), (129, false)]);
        // It was announced.
        assert_eq!(changes(true, |_| LARGE), [(0, true)]);
        assert_eq!(changes(true, |_| LARGE - 1), []);
    }

    #[test]
    fn a_window_does_not_go_back_and_forth() {
        // The size changes around the limit.
        let around = |frame: u64| LARGE - 100_000 * (frame / 20 % 2);
        assert_eq!(changes(false, around), [(15, true)]);
        // Short breaks, and small changes between.
        let breaks = |frame: u64| LARGE * u64::from(frame % 40 < 20);
        assert_eq!(changes(false, breaks), [(15, true)]);
        // Many short motions never last.
        let short = |frame: u64| LARGE * u64::from(frame % 30 < 12);
        assert_eq!(changes(false, short), []);
    }

    #[test]
    fn a_motion_begins_again_after_a_break_without_frames() {
        let mut policy = Policy::default();
        let at = Duration::from_millis;
        assert!(!policy.wants_gpu(at(0), LARGE, false));
        assert!(!policy.wants_gpu(at(1000), LARGE, false));
        assert!(!policy.wants_gpu(at(1090), LARGE, false));
        assert!(!policy.wants_gpu(at(1180), LARGE, false));
        assert!(policy.wants_gpu(at(1270), LARGE, false));
        // The window rested. What comes after that has to last again.
        assert!(!policy.wants_gpu(at(3000), LARGE, false));
        assert!(!policy.wants_gpu(at(3090), LARGE, false));
        assert!(!policy.wants_gpu(at(3180), LARGE, false));
        assert!(policy.wants_gpu(at(3270), LARGE, false));
        // A small change after a rest is for the CPU.
        assert!(!policy.wants_gpu(at(5000), 10, false));
    }

    #[test]
    fn only_what_is_drawn_again_of_moving_pictures_counts() {
        use wadi_ui_core::{BoxShape, Command, Margin, PixelRect, Transform};
        let rect = |left, right| PixelRect {
            left,
            top: 0,
            right,
            bottom: 100,
        };
        let picture = |rect| Shape::Image {
            rect,
            raster: None,
            tint: None,
        };
        let page = Shape::Box(BoxShape {
            rect: rect(0, 1000),
            radius: 0.0,
            background: crate::Color::rgb(1, 2, 3),
            border: 0,
            border_color: crate::Color::TRANSPARENT,
        });
        let turned = |shape, bounds| {
            let mut command = Command::new(shape, bounds);
            command.transform = Some(Arc::new(Transform([0.0, 1.0, -1.0, 0.0, 0.0, 0.0])));
            command
        };
        let count = |commands: &[Command], areas: &[PixelRect]| {
            let mut changed = Areas::default();
            areas.iter().for_each(|area| changed.add(*area));
            moving_pixels(&Frame {
                width: 1000,
                height: 100,
                margin: Margin::default(),
                radius: 0.0,
                time: Duration::ZERO,
                commands,
                changed: &changed,
            })
        };
        let all = [rect(0, 1000)];
        let at_rest = Command::new(picture(rect(0, 500)), rect(0, 500));
        assert_eq!(count(&[at_rest], &all), 0);
        assert_eq!(count(&[turned(page, rect(0, 1000))], &all), 0);
        let moving = [turned(picture(rect(0, 500)), rect(0, 500))];
        assert_eq!(count(&moving, &all), 500 * 100);
        assert_eq!(count(&moving, &[rect(490, 600)]), 10 * 100);
        assert_eq!(count(&moving, &[rect(0, 30), rect(400, 500)]), 130 * 100);
        assert_eq!(count(&moving, &[]), 0);
        // Many of them in one place are not more than what changes there.
        let many = [&moving[..], &moving, &moving].concat();
        assert_eq!(count(&many, &[rect(0, 600)]), 600 * 100);
    }

    #[test]
    fn a_lost_gpu_changes_nothing_that_can_be_seen() {
        use crate::{App, Color, Headless, Property, Viewport};
        let app = App::new();
        let mut ui = Headless::new(&app, Viewport::new(60, 40, 1.0).unwrap());
        if let Err(why) = ui.use_gpu(true) {
            return eprintln!("not tested: {why}");
        }
        let root = ui.tree().root();
        for (step, color) in [Color::rgb(250, 100, 50), Color::rgb(5, 6, 7)]
            .into_iter()
            .enumerate()
        {
            if step == 1 {
                match &app.shared().painters.gpu.state {
                    State::Ready(painter) => painter.lose(),
                    other => panic!("{other:?}"),
                }
            }
            ui.tree_mut()
                .set(root, Property::Background, color)
                .unwrap();
            assert_eq!(ui.draw(), Ok(true));
            let pixels = ui.picture().pixels.as_chunks::<4>().0;
            let expected = [color.r, color.g, color.b, 255];
            assert!(pixels.iter().all(|pixel| *pixel == expected));
        }
        let counters = ui.counters();
        assert_eq!((counters.frames, counters.gpu_frames), (2, 1));
        assert_eq!(counters.painted_pixels, 2 * 60 * 40);
        // It would fail again.
        assert!(ui.use_gpu(true).is_err());
        assert!(!app.has_gpu());
    }
}
