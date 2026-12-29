//! Build twice: normal timing, then --cfg allocation_probe for allocation counts.
use dbreeze::text_bm25::tokenize;
use std::{env, fs, hint::black_box, time::Instant};

#[cfg(allocation_probe)]
mod allocations {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    struct Meter;
    #[global_allocator]
    static ALLOCATOR: Meter = Meter;
    pub static BYTES: AtomicUsize = AtomicUsize::new(0);

    // SAFETY: the allocator forwards all original pointers, alignments and
    // sizes to System without allocating inside the instrumentation.
    unsafe impl GlobalAlloc for Meter {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            BYTES.fetch_add(layout.size(), Relaxed);
            unsafe { System.alloc(layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            BYTES.fetch_add(layout.size(), Relaxed);
            unsafe { System.alloc_zeroed(layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            BYTES.fetch_add(size, Relaxed);
            unsafe { System.realloc(ptr, layout, size) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }
}

fn bytes() -> usize {
    #[cfg(allocation_probe)]
    return allocations::BYTES.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(allocation_probe))]
    0
}

fn main() {
    let source = fs::read_to_string(env::args().nth(1).unwrap()).unwrap();
    let repeat: usize = env::args().nth(2).unwrap().parse().unwrap();
    let work = || black_box(tokenize(black_box(&source))).len();
    let count = work();
    for _ in 0..3 {
        assert_eq!(work(), count);
    }
    let before = bytes();
    let start = Instant::now();
    for _ in 0..repeat {
        assert_eq!(work(), count);
    }
    let elapsed = start.elapsed().as_nanos();
    let allocated = (bytes() - before) / repeat;
    println!("{count},{elapsed},{allocated}");
}
