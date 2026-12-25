//! A rack must not allocate while it plays, also when its chain is changed.

use cantrips::rack::{Effect, Kind, Rack, make};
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
    let mut rack = Rack::new(48_000).expect("valid");
    for &kind in Kind::ALL {
        assert!(
            rack.insert(usize::MAX, make(kind, 48_000).expect("valid"))
                .is_ok()
        );
    }
    // Made before, as an app makes them where memory may be asked for. What is taken out comes back here.
    let mut spare: Vec<Box<dyn Effect>> = Vec::with_capacity(16);
    for &kind in Kind::ALL {
        spare.push(make(kind, 48_000).expect("valid"));
    }
    let (mut left, mut right) = (vec![0.25; 256], vec![0.5; 256]);
    // Every kind is in the rack, and its place takes its turn below.
    let kinds = Kind::ALL.len();
    // What the duck listens to: loud, silent and no number by turns.
    let key: Vec<f32> = (0..256).map(|n| [0.9, 0.0, f32::NAN][n / 50 % 3]).collect();

    let before = CALLS.with(Cell::get);
    for n in 0..200 {
        let knobs = rack.knobs(n % kinds).map_or(0, <[_]>::len);
        for knob in 0..knobs {
            rack.set(n % kinds, knob, n as f32 * 0.37);
        }
        match n % 20 {
            // Each of these comes ten times, at a place that changes.
            3 => assert!(rack.set_bypass(n % kinds, true)),
            7 => assert!(rack.move_to(n % kinds, (n / 20) % kinds)),
            11 => assert!(rack.set_bypass(n % kinds, false)),
            13 => {
                // One out, another in, and what has faded out is taken back.
                assert!(rack.remove(n % kinds));
                if let Some(effect) = spare.pop() {
                    assert!(rack.insert(2, effect).is_ok());
                }
            }
            17 => rack.reset(),
            _ => {}
        }
        while let Some(effect) = rack.take_removed() {
            spare.push(effect);
        }
        left.fill(0.25);
        right.fill(0.5);
        right[0] = f32::NAN;
        if n % 2 == 0 {
            assert!(rack.process(&mut left, &mut right).is_ok());
        } else {
            assert!(rack.process_with_key(&mut left, &mut right, &key).is_ok());
        }
        assert!(rack.process(&mut left, &mut right[..9]).is_err());
        assert!(
            rack.process_with_key(&mut left, &mut right, &key[..9])
                .is_err()
        );
        assert!(left.iter().chain(&right).all(|x| x.is_finite()));
    }
    let after = CALLS.with(Cell::get);
    assert_eq!(after, before);
    assert!(left[0] != 0.25);
    assert_eq!((rack.len(), spare.len(), rack.faults()), (kinds, kinds, 0));
}
