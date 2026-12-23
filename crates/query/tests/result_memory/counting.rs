//! Counts what this benchmark's binary holds on the heap: live bytes, live
//! allocations and the process's resident size.
//!
//! Not here: what is measured when (`main.rs`) and how it is printed
//! (`report.rs`). The counting allocator exists only in this test binary.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

static BYTES: AtomicUsize = AtomicUsize::new(0);
/// Each size rounded up to 16 bytes, as macOS's malloc hands them out.
static ROUNDED: AtomicUsize = AtomicUsize::new(0);
static COUNT: AtomicUsize = AtomicUsize::new(0);

pub struct Counting;

fn rounded(size: usize) -> usize {
    size.max(1).next_multiple_of(16)
}

fn add(size: usize) {
    BYTES.fetch_add(size, Ordering::Relaxed);
    ROUNDED.fetch_add(rounded(size), Ordering::Relaxed);
    COUNT.fetch_add(1, Ordering::Relaxed);
}

fn remove(size: usize) {
    BYTES.fetch_sub(size, Ordering::Relaxed);
    ROUNDED.fetch_sub(rounded(size), Ordering::Relaxed);
    COUNT.fetch_sub(1, Ordering::Relaxed);
}

// SAFETY: every call is passed to `System` unchanged; only counters are added.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract is `System`'s.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            add(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as above.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            add(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) };
        remove(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as above.
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() {
            remove(layout.size());
            add(new_size);
        }
        new
    }
}

/// The heap at one moment.
#[derive(Clone, Copy)]
pub struct Heap {
    pub bytes: f64,
    pub rounded: f64,
    pub count: f64,
}

pub fn heap() -> Heap {
    Heap {
        bytes: BYTES.load(Ordering::Relaxed) as f64,
        rounded: ROUNDED.load(Ordering::Relaxed) as f64,
        count: COUNT.load(Ordering::Relaxed) as f64,
    }
}

/// The process's resident size in MB, as `ps` says it (macOS and Linux);
/// NaN where there is no `ps`.
pub fn resident_mb() -> f64 {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output();
    out.ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map_or(f64::NAN, |kb| kb / 1024.)
}
