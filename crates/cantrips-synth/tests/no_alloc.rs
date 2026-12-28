//! Nothing allocates or frees after `new`.
//!
//! A counting allocator counts what this thread asks for and gives back while a flag is set. Everything a
//! program does with an instrument while it plays happens inside that window: notes, stealing, both modes,
//! every control, the all-off calls, a full queue, bad numbers, and the parts on their own.

#![allow(unsafe_code)]

mod util;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use cantrips_synth::{
    Envelope, Filter, Glide, Hat, Instrument, Kick, Lfo, LfoShape, Mode, Noise, NoteId, Oscillator,
    Param, Params, Shape, Snare, TuningTable, Voice,
};
use util::{Lcg, TABLE, classic};

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<usize> = const { Cell::new(0) };
    static BYTES: Cell<usize> = const { Cell::new(0) };
}

/// Counts one call of the allocator that asks for `bytes` (0 when it gives memory back).
fn count(bytes: usize) {
    if ACTIVE.try_with(Cell::get).unwrap_or(false) {
        let _ = CALLS.try_with(|calls| calls.set(calls.get() + 1));
        let _ = BYTES.try_with(|sum| sum.set(sum.get() + bytes));
    }
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller's guarantees are passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: as above.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count(0);
        // SAFETY: as above.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        // SAFETY: as above.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Runs `f` as if on the audio thread and returns how often this thread allocated or freed meanwhile.
fn audio_thread(f: impl FnOnce()) -> usize {
    CALLS.with(|calls| calls.set(0));
    BYTES.with(|sum| sum.set(0));
    ACTIVE.with(|active| active.set(true));
    f();
    ACTIVE.with(|active| active.set(false));
    CALLS.with(Cell::get)
}

#[test]
fn the_counter_sees_an_allocation() {
    assert!(audio_thread(|| drop(std::hint::black_box(vec![1u8; 64]))) >= 2);
}

#[test]
fn playing_never_allocates() {
    let mut synth = classic(48_000, 16);
    let (mut left, mut right) = (vec![0.0f32; 128], vec![0.0f32; 128]);
    let mut random = Lcg(3);
    let calls = audio_thread(|| {
        for block in 0..1_500 {
            for _ in 0..random.below(5) {
                let id = NoteId(random.below(60) as u64);
                match random.below(5) {
                    0 => drop(synth.note_off(id, random.below(128))),
                    1 => drop(synth.note_on(id, f32::NAN, 1.0, 0)),
                    _ => drop(synth.note_on(
                        id,
                        30.0 + random.below(70) as f32,
                        random.unit(),
                        random.below(400),
                    )),
                }
            }
            let control = random.below(TABLE.len() + 1);
            synth.set_position(control, random.unit());
            synth.set(control, f32::NAN);
            synth.set_at(control, random.unit(), random.below(300));
            match block % 250 {
                50 => synth.set_tuning(TuningTable::equal_temperament(432.0)),
                75 => {
                    synth.set_note_pitch(NoteId(1), 67.0);
                    synth.set_note_expression(NoteId(1), 0.7, 1.2);
                }
                100 => synth.set_mode(Mode::Mono),
                125 => {
                    synth.set_note_pitch(NoteId(2), 62.0);
                    synth.set_note_expression(NoteId(2), 1.3, -1.0);
                }
                150 => synth.set_glide(random.unit()),
                175 => synth.reseed(block as u32),
                200 => synth.set_mode(Mode::Poly),
                220 => synth.all_notes_off(),
                240 => synth.all_sound_off(),
                245 => {
                    // More than the queue holds.
                    for n in 0..300u64 {
                        synth.note_on(NoteId(n), 60.0, 0.5, 64);
                    }
                    synth.set_note_pitch(NoteId(0), 64.0);
                    synth.set_note_expression(NoteId(0), 0.5, -0.5);
                }
                _ => {}
            }
            synth.process(&mut left, &mut right);
            std::hint::black_box((
                synth.sounding(),
                synth.faults(),
                synth.get(control),
                synth.index("cutoff"),
            ));
        }
    });
    assert_eq!(calls, 0);
}

/// Hits a drum of each kind many times, also while it rings, with every control on the move and with controls
/// that are missing.
fn hits<V: Voice, const N: usize>(make: impl FnMut(usize) -> V, table: [Param; N]) -> usize {
    let mut drums = Instrument::new(48_000, &table, 2, make).unwrap();
    let mut alone = Instrument::new(48_000, &[], 1, |_| Kick::new(48_000)).unwrap();
    let (mut left, mut right) = (vec![0.0f32; 128], vec![0.0f32; 128]);
    let mut random = Lcg(11);
    audio_thread(|| {
        for _ in 0..1_500 {
            if random.below(3) == 0 {
                let id = NoteId(random.below(4) as u64);
                drums.note_on(id, 60.0, random.unit(), random.below(128));
                drums.note_off(id, random.below(256));
                alone.note_on(id, 36.0, 1.0, 0);
            }
            let control = random.below(N + 1);
            drums.set_position(control, random.unit());
            drums.set(control, f32::NAN);
            drums.process(&mut left, &mut right);
            alone.process(&mut left, &mut right);
        }
    })
}

#[test]
fn the_drums_never_allocate() {
    assert_eq!(hits(|_| Kick::new(48_000), Kick::TABLE), 0);
    assert_eq!(hits(|n| Snare::new(48_000, n), Snare::TABLE), 0);
    assert_eq!(hits(|n| Hat::new(48_000, n), Hat::TABLE), 0);
}

#[test]
fn the_parts_never_allocate() {
    let mut osc = Oscillator::new(48_000, Shape::Saw);
    let mut noise = Noise::new(1);
    let mut filter = Filter::new(48_000);
    let mut env = Envelope::new(48_000);
    let mut lfo = Lfo::new(48_000, LfoShape::Triangle);
    let mut glide = Glide::new(48_000, 0.01, 0.0);
    let mut controls = Params::new(48_000, &TABLE);
    let mut block = vec![0.0f32; 256];
    let calls = audio_thread(|| {
        for n in 0..200 {
            osc.set_blend(n as f32 * 0.02);
            osc.set_width(0.1 + n as f32 * 0.004);
            osc.process(100.0 + n as f32 * 40.0, &mut block);
            filter.set(200.0 + n as f32 * 90.0, 0.5 + n as f32 * 0.05);
            filter.set_blend(n as f32 * 0.01);
            filter.process(&mut block);
            std::hint::black_box(filter.response(1_000.0));
            env.set(0.001 * n as f32, 0.1, 0.5, 0.2);
            env.gate(n % 3 != 0);
            env.process(&mut block);
            lfo.process(n as f32, &mut block);
            glide.process(n as f32, &mut block);
            noise.process(&mut block);
            controls.set_position(n % TABLE.len(), 0.01 * (n % 100) as f32);
            std::hint::black_box(controls.tick());
        }
    });
    assert_eq!(calls, 0);
}

#[test]
fn an_instrument_of_16_notes_is_small() {
    // Everything `new` asks for: 32 voices, the waiting notes, the controls of a chunk, the limiter.
    let mut synth = None;
    audio_thread(|| synth = Some(classic(48_000, 16)));
    let heap = BYTES.with(Cell::get);
    let whole = heap + size_of_val(&synth);
    println!("an instrument of 16 notes: {heap} bytes asked for in `new`, {whole} with itself");
    assert!(
        whole > 32 * size_of::<util::Classic>() && whole < 24 * 1024,
        "{whole} bytes"
    );
}
