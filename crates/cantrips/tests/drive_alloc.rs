//! Driving a sound must not allocate.

use cantrips::drive::{Drive, DriveConfig};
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
    let mut drive = Drive::new(48_000, 2, DriveConfig::DEFAULT).expect("valid");
    let (mut left, mut right) = (vec![0.25; 256], vec![0.5; 256]);
    let before = CALLS.with(Cell::get);
    for n in 0..100 {
        drive.set_config(DriveConfig {
            drive_db: n as f32,
            tone_hz: 300.0 * n as f32,
            level_db: -6.0,
        });
        let done = drive.process(&mut [&mut left, &mut right]);
        assert!(done.is_ok());
        if n % 30 == 7 {
            drive.reset();
        }
    }
    let after = CALLS.with(Cell::get);
    assert!(left[0] != 0.25);
    assert_eq!(after, before);
}
