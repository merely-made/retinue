use core::alloc::{GlobalAlloc, Layout};
use core::sync::atomic::{AtomicUsize, Ordering};

use embedded_alloc::LlffHeap;

pub struct TrackingHeap {
    inner: LlffHeap,
    high_water: AtomicUsize,
    allocation_failures: AtomicUsize,
}

impl TrackingHeap {
    pub const fn empty() -> Self {
        Self {
            inner: LlffHeap::empty(),
            high_water: AtomicUsize::new(0),
            allocation_failures: AtomicUsize::new(0),
        }
    }

    #[allow(unsafe_code)]
    pub unsafe fn init(&self, start_addr: usize, size: usize) {
        unsafe { self.inner.init(start_addr, size) };
    }

    fn note_high_water(&self) {
        let used = self.inner.used();
        let mut known = self.high_water.load(Ordering::Relaxed);
        while used > known {
            match self.high_water.compare_exchange_weak(
                known,
                used,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(current) => known = current,
            }
        }
    }

    pub fn used(&self) -> usize {
        self.inner.used()
    }

    pub fn free(&self) -> usize {
        self.inner.free()
    }

    pub fn high_water(&self) -> usize {
        self.high_water.load(Ordering::Relaxed)
    }

    pub fn allocation_failures(&self) -> usize {
        self.allocation_failures.load(Ordering::Relaxed)
    }
}

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for TrackingHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let allocation = unsafe { self.inner.alloc(layout) };
        if !allocation.is_null() {
            self.note_high_water();
        } else {
            self.allocation_failures.fetch_add(1, Ordering::Relaxed);
        }
        allocation
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { self.inner.dealloc(ptr, layout) };
    }
}
