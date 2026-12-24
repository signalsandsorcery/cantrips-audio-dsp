use cantrips::reverb::{Reverb, ReverbConfig};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local!(static CALLS: Cell<usize> = const { Cell::new(0) });

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = CALLS.try_with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ = CALLS.try_with(|c| c.set(c.get() + 1));
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn a_reverb_never_allocates_while_it_runs() {
    let mut room = Reverb::new(48_000, ReverbConfig::DEFAULT).unwrap();
    let (mut a, mut b) = ([0.0_f32; 128], [0.0_f32; 128]);
    let before = CALLS.with(Cell::get);
    for i in 0..1_000 {
        a.fill(if i % 3 == 0 { 1.0 } else { 0.1 });
        b.fill(f32::NAN);
        room.process(&mut a, &mut b).unwrap();
        room.set_config(ReverbConfig {
            decay_ms: 100.0 + i as f32,
            pre_delay_ms: i as f32 % 250.0,
            ..ReverbConfig::DEFAULT
        });
    }
    room.reset();
    assert_eq!(CALLS.with(Cell::get), before);
}
