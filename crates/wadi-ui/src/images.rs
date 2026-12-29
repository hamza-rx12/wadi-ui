//! The application reserves the output bytes before queueing work. The worker never
//! holds the queue lock during file access, decoding, resizing or painting.

mod decode;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::Duration;

use crate::App;
use crate::messages::Waker;
use wadi_ui_core::{Fonts, Frame, Image, ImageError, ImageLoad, MAX_PIXELS, View};

type Size = (u32, u32);
type Key = (wadi_ui_core::ImageKey, Size);

/// Image work and the current charge against the application's cache limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageStats {
    /// Bytes reserved for queued, decoding and cached RGBA output.
    pub bytes: usize,
    /// The application's limit in bytes.
    pub limit: usize,
    /// Number of jobs started, including failures.
    pub started: u64,
    /// Number of successful decodes.
    pub decoded: u64,
    /// Whether a worker still has work.
    pub busy: bool,
}

struct Entry {
    load: ImageLoad,
    used: u64,
    bytes: usize,
}

#[derive(Default)]
struct State {
    entries: HashMap<Key, Entry>,
    jobs: VecDeque<(Key, Image)>,
    clock: u64,
    stats: ImageStats,
}

#[derive(Clone)]
pub(crate) struct Images(Arc<Mutex<State>>, Arc<Condvar>);

impl std::fmt::Debug for Images {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.lock().stats.fmt(f)
    }
}

impl Default for Images {
    fn default() -> Self {
        let mut state = State::default();
        state.stats.limit = 16 * 1024 * 1024;
        Self(Arc::new(Mutex::new(state)), Arc::default())
    }
}

impl App {
    /// Sets the limit in bytes for target pixels shared by all windows (default 16 MiB).
    /// Set it before drawing. Reducing it below what is on screen fails. Sources
    /// supplied by the application and one decoder's scratch space are separate.
    pub fn set_image_limit(&self, bytes: usize) -> Result<(), ImageError> {
        let shared = self.shared();
        let mut state = shared.images.lock();
        if !state.make_room(bytes) {
            return Err(ImageError::NoRoom);
        }
        state.stats.limit = bytes;
        Ok(())
    }

    /// Waits for the current batch, for headless snapshots and tests. Call
    /// [Headless::draw](crate::Headless::draw) again afterwards. A window
    /// wakes automatically and should never wait for images.
    pub fn wait_for_images(&self) {
        let queue = self.shared().images.clone();
        let _idle = queue
            .1
            .wait_while(queue.lock(), |s| s.stats.busy)
            .unwrap_or_else(|e| e.into_inner());
    }

    /// Work done by the shared image cache.
    pub fn image_stats(&self) -> ImageStats {
        self.shared().images.lock().stats
    }
}

impl State {
    fn remove(&mut self, key: &Key) {
        if let Some(entry) = self.entries.remove(key) {
            self.stats.bytes -= entry.bytes;
            if entry.load.get().is_none() {
                self.jobs.retain(|(other, _)| other != key);
            }
        }
    }

    fn make_room(&mut self, limit: usize) -> bool {
        while self.stats.bytes > limit {
            let unused = self
                .entries
                .iter()
                .filter(|(_, e)| Arc::strong_count(&e.load) == 1);
            let Some((key, _)) = unused.min_by_key(|(_, e)| e.used) else {
                return false;
            };
            self.remove(&key.clone());
        }
        true
    }

    fn request(&mut self, image: &Image, size: Size) -> ImageLoad {
        let error = |e| Arc::new(OnceLock::from(Err(e)));
        let side = 1..=MAX_PIXELS;
        if !side.contains(&size.0) || !side.contains(&size.1) {
            return error(ImageError::TooLarge);
        }
        let key = (image.key(), size);
        self.clock += 1;
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.used = self.clock;
            return entry.load.clone();
        }
        let bytes = size.0 as usize * size.1 as usize * 4;
        let Some(left) = self.stats.limit.checked_sub(bytes) else {
            return error(ImageError::NoRoom);
        };
        if !self.make_room(left) {
            return error(ImageError::NoRoom);
        }
        self.stats.bytes += bytes;
        let load = ImageLoad::default();
        self.jobs.push_back((key.clone(), image.clone()));
        self.entries.insert(
            key,
            Entry {
                load: load.clone(),
                used: self.clock,
                bytes,
            },
        );
        load
    }
}

impl Images {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn frame<'a>(
        &self,
        view: &'a mut View,
        now: Duration,
        fonts: &mut Fonts,
        waker: impl FnOnce() -> Option<Arc<Waker>>,
    ) -> Option<Frame<'a>> {
        // During collection the view returns its previous loads and takes the
        // ones it still needs. Nobody may mistake that interval for removal.
        let mut state = self.lock();
        let frame = view.frame_with_images(now, fonts, |image, size| state.request(image, size));
        if !state.stats.busy && !state.jobs.is_empty() {
            let queue = self.clone();
            let started = waker().is_some_and(|wake| {
                std::thread::Builder::new()
                    .name("pictures".into())
                    .spawn(move || queue.work(wake))
                    .is_ok()
            });
            state.stats.busy = started;
            if !started {
                while let Some((key, _)) = state.jobs.pop_front() {
                    if let Some(entry) = state.entries.get(&key) {
                        let _ = entry.load.set(Err(ImageError::Worker));
                    }
                }
            }
        }
        frame
    }

    fn work(&self, wake: Arc<Waker>) {
        loop {
            let mut state = self.lock();
            let Some((key, image)) = state.jobs.pop_front() else {
                state.stats.busy = false;
                self.1.notify_all();
                return;
            };
            let Some(entry) = state.entries.get(&key) else {
                continue;
            };
            let slot = Arc::downgrade(&entry.load);
            if slot.strong_count() < 2 {
                state.remove(&key);
                continue;
            }
            state.stats.started += 1;
            drop(state);
            let cancelled = || {
                if slot.strong_count() >= 2 {
                    return false;
                }
                let mut state = self.lock();
                if slot.strong_count() == 1 {
                    state.remove(&key);
                }
                slot.strong_count() == 0
            };
            let result = decode::read(&image, key.1, &cancelled);
            let mut state = self.lock();
            let Some(entry) = state.entries.get(&key) else {
                continue;
            };
            if !Weak::ptr_eq(&slot, &Arc::downgrade(&entry.load)) {
                continue;
            }
            if slot.strong_count() < 2 {
                state.remove(&key);
                continue;
            }
            let success = result.is_ok();
            let _ = entry.load.set(result);
            state.stats.decoded += u64::from(success);
            drop(state);
            wake.wake();
        }
    }
}
