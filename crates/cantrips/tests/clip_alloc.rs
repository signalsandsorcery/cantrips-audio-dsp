//! Reading and cutting a clip must not allocate.

use cantrips::clip::{Clip, Fade};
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
fn audio_thread_calls_do_not_allocate() {
    let sound = [vec![0.25f32; 10_000], vec![0.5f32; 10_000]];
    let (mut left, mut right) = (vec![0.0; 256], vec![0.0; 256]);
    let mut clip = Clip::whole(&sound);
    (clip.fade_in, clip.fade_out) = (Fade::over(3_000), Fade::equal_power(4_000));
    let before = CALLS.with(Cell::get);
    let parts = clip.split(5_000);
    if let Some((first, second)) = &parts {
        for at in (-500..12_000).step_by(256) {
            first.mix(at, &mut [&mut left, &mut right]);
            second.mix(at - 5_000, &mut [&mut left, &mut right]);
        }
    }
    let after = CALLS.with(Cell::get);
    assert!(parts.is_some() && left[0] > 0.0);
    assert_eq!(after, before);
}
