//! Playing and every setting must not allocate.

use cantrips::stretch::Stretch;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: every call is passed on unchanged to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.with(|calls| calls.set(calls.get() + 1));
        // SAFETY: the caller keeps the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        CALLS.with(|calls| calls.set(calls.get() + 1));
        // SAFETY: the caller keeps the contract of `dealloc`.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn the_audio_thread_does_not_allocate() {
    let sound: Vec<f32> = (0..200_000).map(|n| (n as f32 * 0.03).sin()).collect();
    let mut stretch = Stretch::new(48_000);
    let (mut left, mut right) = ([0.0; 128], [0.0; 128]);
    let before = CALLS.with(Cell::get);
    for block in 0..4_000usize {
        match block % 97 {
            0 => stretch.set_speed(0.5 + (block % 16) as f64 / 10.0),
            10 => stretch.set_pitch(0.5 + (block % 16) as f64 / 10.0),
            20 => stretch.set_loop(Some((block, block + 500 + block % 9_000))),
            50 => stretch.set_loop(None),
            70 => stretch.seek(block * 131 % 210_000),
            _ => {}
        }
        stretch.process(&sound[..], &mut [&mut left, &mut right]);
    }
    assert_eq!(CALLS.with(Cell::get), before);
}
