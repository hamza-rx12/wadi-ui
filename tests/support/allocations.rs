//! Counts the memory that the current thread allocates, and on request that of all threads. Shared by tests and
//! benchmarks.

#![allow(dead_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

thread_local! {
    // Neither value allocates or needs dropping, so the allocator may use them.
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static LIVE_BYTES: Cell<i64> = const { Cell::new(0) };
}

static COUNTS_ALL: AtomicBool = AtomicBool::new(false);
static ALL_LIVE_BYTES: AtomicI64 = AtomicI64::new(0);

struct Counting;

#[global_allocator]
static COUNTING: Counting = Counting;

fn count(allocations: u64, bytes: i64) {
    ALLOCATIONS.set(ALLOCATIONS.get() + allocations);
    LIVE_BYTES.set(LIVE_BYTES.get() + bytes);
    if COUNTS_ALL.load(Ordering::Relaxed) {
        ALL_LIVE_BYTES.fetch_add(bytes, Ordering::Relaxed);
    }
}

// SAFETY: every call goes to `System` with the same arguments, and its result is returned
// unchanged. Counting touches only numbers of the current thread. The default `alloc_zeroed`
// and `realloc` of the trait use the two functions below.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(1, layout.size() as i64);
        // SAFETY: the caller keeps the promises that `System` needs.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        count(0, -(layout.size() as i64));
        // SAFETY: `pointer` came from `System.alloc` with this layout.
        unsafe { System.dealloc(pointer, layout) }
    }
}

/// How often this thread asked for memory so far.
pub fn allocations() -> u64 {
    ALLOCATIONS.get()
}

/// Bytes that this thread asked for and has not returned.
pub fn live_bytes() -> i64 {
    LIVE_BYTES.get()
}

/// Bytes that all threads together asked for and have not returned, since the first call of this.
pub fn live_bytes_of_all() -> i64 {
    COUNTS_ALL.store(true, Ordering::Relaxed);
    ALL_LIVE_BYTES.load(Ordering::Relaxed)
}
