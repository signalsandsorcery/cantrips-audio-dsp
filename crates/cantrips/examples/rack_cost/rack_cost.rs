//! What the rack and its effects cost, behind plain exported functions: `tools/rack-cost.mjs` runs this as wasm and
//! takes the time, since a program in wasm has no clock of its own.

use cantrips::rack::{Effect, Kind, Rack, make};
use std::cell::RefCell;
use std::hint::black_box;

const RATE: u32 = 48_000;
/// The effects that are measured: those that need no key.
const FIVE: [Kind; 5] = [
    Kind::Delay,
    Kind::Chorus,
    Kind::Filter,
    Kind::Drive,
    Kind::Tremolo,
];
/// An AudioWorklet block.
const BLOCK: usize = 128;
/// Blocks in one run of a case that plays.
const BLOCKS: u32 = 2_000;
/// Delay boxes made, and dropped again, in one run of the case that makes them.
const MAKES: u32 = 20;
/// The cases from here on make effects and play nothing. The first drops each box at once, so the next one gets
/// its memory. The second keeps them, so each box gets memory that the program has to ask its host for.
const MAKING: u32 = 9;
const KEEPING: u32 = 10;
/// Delay boxes made and kept in one run of these cases: one, so that their figures are single boxes.
const KEPT: u32 = 1;
/// The last case: the program takes memory for some delay boxes when the case is made ready, and gives it back at
/// once, so that its own allocator holds it. Then boxes come and go in turn, never more than that many at a time,
/// with a small effect made and kept between them. The program should not have to ask its host again.
const RESERVED: u32 = 11;
/// Delay boxes that the last case takes memory for.
const RESERVE: usize = 4;
/// The duck alone, under a key that is loud for sixteen blocks and silent for sixteen, so that it always goes down
/// or comes back; and the duck under a silent key, where it changes nothing.
const DUCKED: u32 = 17;
const SILENT_KEY: u32 = 18;
/// Blocks of noise that go round as the sound.
const NOISE: usize = 64;

struct Rig {
    case: u32,
    rack: Rack,
    noise: [Vec<f32>; 2],
    /// What the duck listens to, as long as the noise. Empty in a case without a key.
    key: Vec<f32>,
    audio: [[f32; BLOCK]; 2],
    played: usize,
    kept: Vec<Box<dyn Effect>>,
}

thread_local!(static RIG: RefCell<Option<Rig>> = const { RefCell::new(None) });

/// One of the ready effects with something to do: repeats that cross sides, a filter that sweeps, a drive that mixes,
/// an equalizer with all three bands turned, a compressor and a limiter that the noise reaches.
fn busy(kind: Kind) -> Option<Box<dyn Effect>> {
    let mut effect = make(kind, RATE).ok()?;
    match kind {
        Kind::Delay => {
            effect.set(1, 0.5);
            effect.set(4, 1.0);
        }
        Kind::Filter => {
            effect.set(2, 4.0);
            effect.set(3, 2.0);
            effect.set(4, 5.0);
        }
        Kind::Drive => effect.set(3, 0.5),
        Kind::Equalizer => {
            effect.set(0, 6.0);
            effect.set(1, -4.0);
            effect.set(2, 3.0);
        }
        Kind::Compressor => effect.set(0, -30.0),
        Kind::Limiter => effect.set(0, -18.0),
        _ => {}
    }
    Some(effect)
}

/// Noise at a quarter of full level, made with whole numbers.
fn noise(mut seed: u64) -> Vec<f32> {
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 40) as f32 / 8_388_608.0 - 1.0) * 0.25
    };
    (0..NOISE * BLOCK).map(|_| next()).collect()
}

impl Rig {
    fn block(&mut self) {
        let from = (self.played % NOISE) * BLOCK;
        let [left, right] = &mut self.audio;
        left.copy_from_slice(&self.noise[0][from..from + BLOCK]);
        right.copy_from_slice(&self.noise[1][from..from + BLOCK]);
        if self.case == 8 && self.played.is_multiple_of(4) {
            // Every four blocks one effect is switched off or on again, so a fade is always under way.
            let turn = self.played / 4;
            self.rack.set_bypass((turn / 2) % 5, turn.is_multiple_of(2));
        }
        self.played += 1;
        // The two sides and the key have one length.
        let _ = match self.key.get(from..from + BLOCK) {
            Some(key) => self.rack.process_with_key(left, right, key),
            None => self.rack.process(left, right),
        };
        black_box(left[0] + right[0]);
    }
}

/// Makes a case ready and plays it for a while. Returns how many units one [`run`] of it does, blocks of 128 frames
/// or delay boxes, or 0 if there is no such case.
///
/// The cases: 0 an empty rack; 1 to 5 one effect, in the order of [`FIVE`]; 6 all five; 7 sixteen; 8 all five
/// with a fade always under way; 9 making a delay box and dropping it; 10 making one and keeping it; 11 making one
/// in memory that was taken at the start, while others go; 12 to 15 one effect, the equalizer, the compressor, the
/// limiter and the reverb; 16 all nine that need no key.
///
/// The duck needs a key, so it has cases of its own: 17 the duck alone under a key that comes and goes, 18 the
/// duck alone under a silent key.
#[unsafe(no_mangle)]
pub extern "C" fn prepare(case: u32) -> u32 {
    let kinds: Vec<Kind> = match case {
        0 | MAKING | KEEPING | RESERVED => Vec::new(),
        1..=5 => vec![FIVE[case as usize - 1]],
        6 | 8 => FIVE.to_vec(),
        7 => FIVE.iter().copied().cycle().take(16).collect(),
        12..=15 => vec![Kind::ALL[case as usize - 7]],
        16 => Kind::ALL[..9].to_vec(),
        DUCKED | SILENT_KEY => vec![Kind::Duck],
        _ => return 0,
    };
    let Ok(mut rack) = Rack::new(RATE) else {
        return 0;
    };
    for kind in kinds {
        let Some(effect) = busy(kind) else {
            return 0;
        };
        if rack.insert(usize::MAX, effect).is_err() {
            return 0;
        }
    }
    RIG.set(Some(Rig {
        case,
        rack,
        noise: [noise(1), noise(2)],
        key: match case {
            // Noise at full level for sixteen blocks, then silence for sixteen.
            DUCKED => (noise(3).chunks(BLOCK).enumerate())
                .flat_map(|(block, samples)| {
                    let level = if (block / 16).is_multiple_of(2) {
                        4.0
                    } else {
                        0.0
                    };
                    samples.iter().map(move |sample| level * sample)
                })
                .collect(),
            SILENT_KEY => vec![0.0; NOISE * BLOCK],
            _ => Vec::new(),
        },
        audio: [[0.0; BLOCK]; 2],
        played: 0,
        // Room for every run of the last case, so that only the boxes ask for memory.
        kept: Vec::with_capacity(128),
    }));
    if case == RESERVED {
        // What a program does once at its start: the boxes are made and dropped, and their memory stays with it.
        let reserve: Vec<_> = (0..RESERVE).map(|_| make(Kind::Delay, RATE)).collect();
        drop(black_box(reserve));
    }
    // The lines fill, and the engine that runs the wasm has time to compile it well.
    run();
    run();
    match case {
        MAKING => MAKES,
        KEEPING | RESERVED => KEPT,
        _ => BLOCKS,
    }
}

/// One run of the case that was made ready.
#[unsafe(no_mangle)]
pub extern "C" fn run() {
    RIG.with_borrow_mut(|rig| {
        let Some(rig) = rig else {
            return;
        };
        if rig.case == MAKING {
            for _ in 0..MAKES {
                drop(black_box(make(Kind::Delay, RATE)));
            }
        } else if rig.case == KEEPING {
            for _ in 0..KEPT {
                rig.kept.extend(black_box(make(Kind::Delay, RATE)));
            }
        } else if rig.case == RESERVED {
            // One delay box goes when all are in use, not always the oldest. Then one comes, and a chorus stays.
            let delays =
                |kept: &[Box<dyn Effect>]| kept.iter().filter(|e| e.knobs().len() == 5).count();
            if delays(&rig.kept) == RESERVE {
                let nth = rig.played % RESERVE;
                let place = rig
                    .kept
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.knobs().len() == 5)
                    .nth(nth);
                if let Some((place, _)) = place {
                    drop(rig.kept.remove(place));
                }
            }
            rig.played += 1;
            rig.kept.extend(black_box(make(Kind::Delay, RATE)));
            rig.kept.extend(make(Kind::Chorus, RATE));
        } else {
            for _ in 0..BLOCKS {
                rig.block();
            }
        }
    });
}
