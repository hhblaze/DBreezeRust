#![forbid(unsafe_code)]
use stats_alloc::{INSTRUMENTED_SYSTEM, StatsAlloc};
use std::alloc::System;

// Only linked into the second measurement process. The timings from that
// process are discarded so the counter overhead cannot bias the benchmark.
#[global_allocator]
static ALLOC: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

pub fn allocated() -> usize {
    ALLOC.stats().bytes_allocated
}

/// Process-wide totals. Only sample this in a dedicated, sequential probe.
pub fn allocation_totals() -> (usize, usize) {
    let stats = ALLOC.stats();
    (stats.bytes_allocated, stats.bytes_deallocated)
}
