use core::fmt::Write as _;

use radio_hand::heap::TrackingHeap;

#[global_allocator]
static HEAP: TrackingHeap = TrackingHeap::empty();

pub const HEAP_SIZE: usize = 96 * 1024;

static mut HEAP_MEMORY: [u8; HEAP_SIZE] = [0; HEAP_SIZE];

pub unsafe fn init() {
    let start = &raw const HEAP_MEMORY as usize;
    unsafe { HEAP.init(start, HEAP_SIZE) };
}

pub fn report() -> radio_face::Text<80> {
    let mut reply = radio_face::Text::<80>::empty();
    let _ = write!(
        &mut reply,
        "heap={}/{} highwater={} free={} failed={}\r\n",
        HEAP.used(),
        HEAP_SIZE,
        HEAP.high_water(),
        HEAP.free(),
        HEAP.allocation_failures(),
    );
    reply
}
