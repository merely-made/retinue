use radio_hand::heap::TrackingHeap;

#[global_allocator]
static HEAP: TrackingHeap = TrackingHeap::empty();

pub const HEAP_SIZE: usize = 48 * 1024;

static mut HEAP_MEMORY: [u8; HEAP_SIZE] = [0; HEAP_SIZE];

pub unsafe fn init(spawner: embassy_executor::Spawner) {
    let start = &raw const HEAP_MEMORY as usize;
    unsafe { HEAP.init(start, HEAP_SIZE) };
    let _ = spawner;
}

pub fn used() -> usize {
    HEAP.used()
}

pub fn free() -> usize {
    HEAP.free()
}

pub fn high_water() -> usize {
    HEAP.high_water()
}

pub fn allocation_failures() -> usize {
    HEAP.allocation_failures()
}
