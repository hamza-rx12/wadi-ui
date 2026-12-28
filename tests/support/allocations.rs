//! Counts the memory that the current thread allocates. Shared by tests and benchmarks.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    // Neither value allocates or needs dropping, so the allocator may use them.
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
    static LIVE_BYTES: Cell<i64> = const { Cell::new(0) };
}

struct Counting;

#[global_allocator]
static COUNTING: Counting = Counting;

fn count(allocations: u64, bytes: i64) {
    ALLOCATIONS.set(ALLOCATIONS.get() + allocations);
    LIVE_BYTES.set(LIVE_BYTES.get() + bytes);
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
#[allow(dead_code)] // Not every test needs it.
pub fn allocations() -> u64 {
    ALLOCATIONS.get()
}

/// Bytes that this thread asked for and has not returned.
pub fn live_bytes() -> i64 {
    LIVE_BYTES.get()
}
