//! The application reserves the output bytes before queueing work. The worker never
//! holds the queue lock during file access, decoding, resizing or painting.

mod decode;
mod svg;

use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::Duration;

use crate::App;
use crate::messages::Waker;
use wadi_ui_core::{Fonts, Frame, Image, ImageError, ImageLoad, MAX_PIXELS, Raster, View};

type Size = (u32, u32);
type Key = (wadi_ui_core::ImageKey, Size);
type Decoded = Result<Raster, ImageError>;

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

impl Entry {
    /// Whether an element waits for it, or its pixels are in a window.
    fn is_used(&self) -> bool {
        let is_shown = |load: &Decoded| load.as_ref().is_ok_and(Raster::is_shared);
        Arc::strong_count(&self.load) > 1 || self.load.get().is_some_and(is_shown)
    }

    /// Whoever shows a failure does not try again with every frame. A new element does.
    fn is_useful(&self) -> bool {
        !matches!(self.load.get(), Some(Err(_))) || self.is_used()
    }
}

#[derive(Default)]
struct State {
    entries: HashMap<Key, Entry>,
    jobs: VecDeque<(Key, Image)>,
    clock: u64,
    stats: ImageStats,
}

#[derive(Clone)]
pub(crate) struct Images {
    state: Arc<Mutex<State>>,
    /// Told when the worker has nothing left to do.
    idle: Arc<Condvar>,
}

impl std::fmt::Debug for Images {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.lock().stats.fmt(f)
    }
}

impl Default for Images {
    fn default() -> Self {
        let mut state = State::default();
        // One picture on a whole 5K monitor. It is a limit, and nothing is taken in advance.
        state.stats.limit = 64 * 1024 * 1024;
        Self {
            state: Arc::new(Mutex::new(state)),
            idle: Arc::default(),
        }
    }
}

impl App {
    /// Sets the limit in bytes for target pixels shared by all windows (default 64 MiB).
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
        let is_busy = |state: &mut State| state.stats.busy;
        let idle = queue.idle.wait_while(queue.lock(), is_busy);
        drop(idle.unwrap_or_else(|e| e.into_inner()));
    }

    /// Work done by the shared image cache.
    pub fn image_stats(&self) -> ImageStats {
        self.shared().images.lock().stats
    }
}

impl State {
    /// Hands out the pixels, or gives back the room for them.
    fn finish(&mut self, key: &Key, result: Decoded) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        match &result {
            Ok(_) => self.stats.decoded += 1,
            Err(_) => self.stats.bytes -= std::mem::take(&mut entry.bytes),
        }
        // Each job does this once.
        let _ = entry.load.set(result);
    }

    fn remove(&mut self, key: &Key) {
        if let Some(entry) = self.entries.remove(key) {
            self.stats.bytes -= entry.bytes;
            if entry.load.get().is_none() {
                self.jobs.retain(|(other, _)| other != key);
            }
        }
    }

    /// Drops the pictures that nobody shows, the oldest first. If that is not enough, all stay.
    fn make_room(&mut self, limit: usize) -> bool {
        let mut excess = self.stats.bytes.saturating_sub(limit);
        if excess == 0 {
            return true;
        }
        let entries = self.entries.iter();
        let unused = entries.filter(|(_, entry)| !entry.is_used());
        let mut unused: Vec<_> = unused
            .map(|(key, entry)| (entry.used, entry.bytes, key.clone()))
            .collect();
        if unused.iter().map(|(_, bytes, _)| bytes).sum::<usize>() < excess {
            return false;
        }
        unused.sort_unstable_by_key(|(used, ..)| *used);
        for (_, bytes, key) in unused {
            if excess == 0 {
                break;
            }
            self.remove(&key);
            excess = excess.saturating_sub(bytes);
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
        if let Some(entry) = self.entries.get_mut(&key).filter(|entry| entry.is_useful()) {
            entry.used = self.clock;
            return entry.load.clone();
        }
        self.entries.retain(|_, entry| entry.is_useful());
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
        self.state.lock().unwrap_or_else(|e| e.into_inner())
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
                    .spawn(move || queue.work(&wake, decode::read))
                    .is_ok()
            });
            state.stats.busy = started;
            if !started {
                while let Some((key, _)) = state.jobs.pop_front() {
                    state.finish(&key, Err(ImageError::Worker));
                }
            }
        }
        frame
    }

    /// Decodes until nothing is left to do.
    fn work(&self, wake: &Waker, read: impl Fn(&Image, Size, &dyn Fn() -> bool) -> Decoded) {
        loop {
            let mut state = self.lock();
            let Some((key, image)) = state.jobs.pop_front() else {
                state.stats.busy = false;
                self.idle.notify_all();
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
            // Most of it is code of others, for files of others. If it panics, only this picture
            // is lost, and the next one still gets its turn.
            let attempt = AssertUnwindSafe(|| read(&image, key.1, &cancelled));
            let result = catch_unwind(attempt).unwrap_or(Err(ImageError::Invalid));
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
            state.finish(&key, result);
            drop(state);
            wake.wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_can_fill_a_large_monitor() {
        let image = Image::rgba(1, 1, vec![0; 4]).unwrap();
        let load = Images::default().lock().request(&image, (5120, 2880));
        assert_eq!(load.get(), None);
    }

    /// Its element can be removed at any moment.
    #[test]
    fn a_picture_that_nobody_wants_any_more_is_dropped() {
        let images = Images::default();
        let all = [1, 2].map(|red| Image::rgba(1, 1, vec![red; 4]).unwrap());
        let loads = [&all[0], &all[1]].map(|image| images.lock().request(image, (3, 3)));
        let loads = Mutex::new(Vec::from(loads));
        let (seen, asks) = (Mutex::new(Vec::new()), all[0].key());
        images.work(&Waker::new().unwrap(), |image, size, cancelled| {
            let before = cancelled();
            loads.lock().unwrap().remove(0);
            // The other one is finished before it notices.
            let after = image.key() == asks && cancelled();
            seen.lock().unwrap().push((before, after));
            decode::read(image, size, &|| false)
        });
        // A panic in there would only cost the picture.
        assert_eq!(seen.into_inner().unwrap(), [(false, true), (false, false)]);
        let state = images.lock();
        assert_eq!((state.stats.started, state.stats.decoded), (2, 0));
        assert_eq!((state.entries.len(), state.stats.bytes), (0, 0));
    }

    #[test]
    fn a_job_ends_with_its_element() {
        let images = Images::default();
        let image = Image::rgba(1, 1, vec![1; 4]).unwrap();
        let load = images.lock().request(&image, (3, 3));
        drop(load);
        let read = |_: &Image, _: Size, _: &dyn Fn() -> bool| panic!("nobody wants it");
        images.work(&Waker::new().unwrap(), read);
        assert_eq!(images.lock().stats, Images::default().lock().stats);

        // Also if it makes room for another one before its turn.
        drop(images.lock().request(&image, (3, 3)));
        assert!(images.lock().make_room(0));
        assert!(images.lock().jobs.is_empty());
    }

    /// Such as those of an element that was just removed.
    #[test]
    fn pixels_in_a_window_keep_their_room() {
        let images = Images::default();
        let image = Image::rgba(1, 1, vec![1; 4]).unwrap();
        let load = images.lock().request(&image, (3, 3));
        images.work(&Waker::new().unwrap(), decode::read);
        let shown = load.get().unwrap().clone().unwrap();
        drop(load);
        assert!(!images.lock().make_room(0));
        assert_eq!(images.lock().stats.bytes, 36);
        drop(shown);
        assert!(images.lock().make_room(0));
        assert_eq!(images.lock().stats.bytes, 0);
    }

    #[test]
    fn a_panic_costs_one_picture() {
        let images = Images::default();
        let bad = Image::rgba(1, 1, vec![0; 4]).unwrap();
        let good = Image::rgba(1, 1, vec![9; 4]).unwrap();
        let loads = [&bad, &good].map(|image| images.lock().request(image, (3, 3)));
        images.lock().stats.busy = true;
        let queue = images.clone();
        let bad = bad.key();
        let worker = std::thread::spawn(move || {
            queue.work(&Waker::new().unwrap(), |image, size, cancelled| {
                assert!(image.key() != bad, "a mistake in a decoder");
                decode::read(image, size, cancelled)
            });
        });
        assert!(worker.join().is_ok());
        assert_eq!(loads[0].get(), Some(&Err(ImageError::Invalid)));
        assert!(matches!(loads[1].get(), Some(Ok(_))));
        let stats = images.lock().stats;
        assert_eq!((stats.busy, stats.bytes), (false, 3 * 3 * 4));
    }
}
