//! What arrives from other threads, and from files.

use std::cell::RefCell;
use std::fmt;
use std::io;
use std::ops::ControlFlow;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use rustix::event::{EventfdFlags, eventfd};

/// So many messages are handled before the windows are drawn again.
const AT_ONCE: usize = 1000;

/// Ends the sleep of the loop from another thread.
#[derive(Debug)]
pub(crate) struct Waker {
    file: OwnedFd,
    /// Whether the loop was woken already and did not look yet. Saves system calls.
    is_awake: AtomicBool,
}

impl Waker {
    pub(crate) fn new() -> io::Result<Self> {
        Ok(Self {
            file: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
            is_awake: AtomicBool::new(false),
        })
    }

    pub(crate) fn wake(&self) {
        if !self.is_awake.swap(true, Ordering::AcqRel) {
            // It only fails if the number inside is at its limit, and then the loop is awake.
            let _ = rustix::io::write(&self.file, &1_u64.to_ne_bytes());
        }
    }

    /// Lets the loop sleep again. Look for messages after this, not before.
    pub(crate) fn reset(&self) {
        let _ = rustix::io::read(&self.file, &mut [0_u8; 8]);
        // A thread that found the loop awake sent its message before. This makes it visible.
        self.is_awake.swap(false, Ordering::AcqRel);
    }
}

impl AsFd for Waker {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}

/// Sends messages to the thread of the interface, from any thread. See
/// [`App::receive`](crate::App::receive).
pub struct Sender<T> {
    messages: mpsc::Sender<T>,
    /// After `messages`, so that the loop finds them gone when this wakes it.
    waker: WakeAtEnd,
}

/// If the last sender goes, its handler can go too.
#[derive(Clone)]
struct WakeAtEnd(Arc<Waker>);

impl Drop for WakeAtEnd {
    fn drop(&mut self) {
        self.0.wake();
    }
}

impl<T> Sender<T> {
    /// Sends a message. Returns it if the application does not exist any more.
    pub fn send(&self, message: T) -> Result<(), T> {
        self.messages.send(message).map_err(|error| error.0)?;
        self.waker.0.wake();
        Ok(())
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Self {
            messages: self.messages.clone(),
            waker: self.waker.clone(),
        }
    }
}

impl<T> fmt::Debug for Sender<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sender").finish_non_exhaustive()
    }
}

/// Messages of any type, with the function that takes them.
pub(crate) trait Inbox {
    /// Handles what is there. Breaks if nothing can arrive any more.
    fn handle(&self) -> ControlFlow<()>;
}

struct Handler<T, F> {
    messages: mpsc::Receiver<T>,
    waker: Arc<Waker>,
    call: RefCell<F>,
}

pub(crate) fn inbox<T: 'static>(
    waker: &Arc<Waker>,
    call: impl FnMut(T) + 'static,
) -> (Sender<T>, Rc<dyn Inbox>) {
    let (sender, messages) = mpsc::channel();
    let handler = Handler {
        messages,
        waker: Arc::clone(waker),
        call: RefCell::new(call),
    };
    let sender = Sender {
        messages: sender,
        waker: WakeAtEnd(Arc::clone(waker)),
    };
    (sender, Rc::new(handler))
}

impl<T, F: FnMut(T)> Inbox for Handler<T, F> {
    fn handle(&self) -> ControlFlow<()> {
        let Ok(mut call) = self.call.try_borrow_mut() else {
            // The function itself made the loop turn. The rest comes when it is back.
            self.waker.wake();
            return ControlFlow::Continue(());
        };
        for _ in 0..AT_ONCE {
            match self.messages.try_recv() {
                Ok(message) => call(message),
                Err(mpsc::TryRecvError::Empty) => return ControlFlow::Continue(()),
                Err(mpsc::TryRecvError::Disconnected) => return ControlFlow::Break(()),
            }
        }
        // There can be more. The windows are drawn in between.
        self.waker.wake();
        ControlFlow::Continue(())
    }
}

/// A file, and the function that runs when it can be read.
pub(crate) trait Watched {
    fn file(&self) -> BorrowedFd<'_>;
    fn call(&self) -> ControlFlow<()>;
}

pub(crate) struct Watch<F, C> {
    pub(crate) file: F,
    pub(crate) call: RefCell<C>,
}

impl<F: AsFd, C: FnMut(&F) -> ControlFlow<()>> Watched for Watch<F, C> {
    fn file(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    fn call(&self) -> ControlFlow<()> {
        match self.call.try_borrow_mut() {
            Ok(mut call) => call(&self.file),
            // The function itself made the loop turn.
            Err(_) => ControlFlow::Continue(()),
        }
    }
}
