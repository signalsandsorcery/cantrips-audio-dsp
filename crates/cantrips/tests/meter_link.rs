//! A level on its way from the thread that measures to the thread that shows.
#![cfg(target_has_atomic = "32")]

use cantrips::meter::{LevelConfig, LevelMeter, MAX_CHANNELS, level_link};

/// Repeatable numbers, made without maths functions.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 32) as u32
    }

    /// Between -1 and 1.
    fn sample(&mut self) -> f32 {
        (self.next() >> 8) as f32 / 8_388_608.0 - 1.0
    }
}

#[test]
fn a_peak_is_taken_once_and_then_a_new_one_begins() {
    let (writer, reader) = level_link();
    assert_eq!(reader.take_peak(0), 0.0);
    assert_eq!(reader.take_peak_db(0), f32::NEG_INFINITY);

    writer.peak(0, 0.5);
    assert_eq!(reader.take_peak(0), 0.5);
    assert_eq!(reader.take_peak(0), 0.0, "the peak was taken");

    writer.peak(0, 0.25);
    assert_eq!(reader.take_peak(0), 0.25, "a new peak, lower than the last");
    writer.peak(0, 1.0);
    assert_eq!(reader.take_peak_db(0), 0.0, "full level is 0 dBFS");
    assert_eq!(reader.take_peak_db(0), f32::NEG_INFINITY);
}

#[test]
fn a_lower_peak_does_not_take_the_place_of_a_higher_one_that_waits() {
    let (writer, reader) = level_link();
    for peak in [0.125, 0.75, 0.5, 0.0, 0.25] {
        writer.peak(0, peak);
    }
    assert_eq!(reader.take_peak(0), 0.75);
}

#[test]
fn the_rms_is_the_latest_one_and_reading_it_does_not_take_it() {
    let (writer, reader) = level_link();
    assert_eq!(reader.rms(0), 0.0);
    assert_eq!(reader.rms_db(0), f32::NEG_INFINITY);
    for rms in [0.5, 0.75, 0.25] {
        writer.rms(0, rms);
    }
    assert_eq!(reader.rms(0), 0.25);
    assert_eq!(
        reader.rms(0),
        0.25,
        "it stays until the next one is written"
    );
    writer.rms(0, 1.0);
    assert_eq!(reader.rms_db(0), 0.0);
}

#[test]
fn each_channel_has_its_own_and_one_that_is_not_there_reads_as_nothing() {
    let (writer, reader) = level_link();
    for channel in 0..MAX_CHANNELS + 3 {
        writer.peak(channel, (channel + 1) as f32 / 16.0);
        writer.rms(channel, (channel + 1) as f32 / 32.0);
    }
    for channel in (0..MAX_CHANNELS).rev() {
        assert_eq!(reader.rms(channel), (channel + 1) as f32 / 32.0);
        assert_eq!(reader.take_peak(channel), (channel + 1) as f32 / 16.0);
    }
    for channel in [MAX_CHANNELS, MAX_CHANNELS + 2, usize::MAX] {
        assert_eq!(reader.take_peak(channel), 0.0);
        assert_eq!(reader.rms(channel), 0.0);
        assert_eq!(reader.take_peak_db(channel), f32::NEG_INFINITY);
        assert_eq!(reader.rms_db(channel), f32::NEG_INFINITY);
    }
}

#[test]
fn what_is_no_number_never_gets_through() {
    let (writer, reader) = level_link();

    // What is not a number changes nothing: the peak that waits and the last RMS stay.
    writer.peak(0, 0.5);
    writer.rms(0, 0.25);
    writer.peak(0, f32::NAN);
    writer.rms(0, f32::NAN);
    assert_eq!(reader.rms(0), 0.25);
    assert_eq!(reader.take_peak(0), 0.5);
    writer.peak(0, -f32::NAN);
    assert_eq!(reader.take_peak(0), 0.0);

    // Infinity is the largest number there is, and a negative number counts by its size.
    for odd in [f32::INFINITY, f32::NEG_INFINITY] {
        writer.peak(0, odd);
        writer.rms(0, odd);
        assert_eq!(reader.rms(0), f32::MAX);
        assert!(reader.rms_db(0).is_finite());
        assert_eq!(reader.take_peak(0), f32::MAX);
        writer.peak(0, odd);
        assert!(reader.take_peak_db(0).is_finite());
    }
    writer.peak(0, -0.5);
    writer.rms(0, -0.125);
    assert_eq!((reader.take_peak(0), reader.rms(0)), (0.5, 0.125));
    writer.peak(0, -0.0);
    assert_eq!(reader.take_peak(0).to_bits(), 0.0f32.to_bits());
}

/// What the link stands on: numbers that are not negative are in the same order as their bits.
#[test]
fn numbers_that_are_not_negative_are_in_the_order_of_their_bits() {
    // Zero, the smallest number there is, the largest below the normal ones, the smallest normal one, and so on.
    let row = [
        0.0,
        f32::from_bits(1),
        f32::from_bits(0x007f_ffff),
        f32::MIN_POSITIVE,
        1e-25,
        0.5,
        1.0 - f32::EPSILON / 2.0,
        1.0,
        1.0 + f32::EPSILON,
        2.0,
        f32::MAX,
    ];
    for pair in row.windows(2) {
        assert!(
            pair[0] < pair[1] && pair[0].to_bits() < pair[1].to_bits(),
            "{pair:?}"
        );
    }
    let mut numbers = Lcg(1);
    for _ in 0..200_000 {
        // Any bits with the sign taken off, but not those that are no number.
        let (a, b) = (
            f32::from_bits(numbers.next() >> 1),
            f32::from_bits(numbers.next() >> 1),
        );
        if a.is_nan() || b.is_nan() {
            continue;
        }
        assert_eq!(a < b, a.to_bits() < b.to_bits(), "{a} and {b}");
        assert_eq!(a == b, a.to_bits() == b.to_bits(), "{a} and {b}");
    }
}

#[test]
fn the_reader_reads_what_the_meter_itself_says() {
    let mut numbers = Lcg(7);
    let sound: [Vec<f32>; 2] = [0.3, 0.02].map(|level| {
        (0..48_000)
            .map(|n| level * numbers.sample() * if n < 30_000 { 1.0 } else { 0.01 })
            .collect()
    });
    let (writer, reader) = level_link();
    let mut meter = LevelMeter::new(48_000, 2, LevelConfig::DEFAULT).unwrap();
    let mut twin = meter.clone();
    assert_eq!(reader.rms_db(0), f32::NEG_INFINITY);

    let (mut at, mut looks) = (0, 0);
    while at < sound[0].len() {
        let count = (97 + at % 400).min(sound[0].len() - at);
        let block = [&sound[0][at..at + count], &sound[1][at..at + count]];
        meter.process(&block).unwrap();
        twin.process(&block).unwrap();
        meter.write_to(&writer);
        at += count;
        // The screen looks after every third block. The twin is asked at the same moments.
        if (at / 97) % 3 == 0 || at == sound[0].len() {
            looks += 1;
            for channel in 0..2 {
                let (peak, rms) = (twin.take_peak_db(channel), twin.rms_db(channel));
                assert_eq!(reader.take_peak_db(channel).to_bits(), peak.to_bits());
                assert!(
                    (reader.rms_db(channel) - rms).abs() <= 1e-5,
                    "{} is not {rms}",
                    reader.rms_db(channel)
                );
            }
        }
    }
    assert!(looks > 20, "{looks} looks");
    // The meter's own peak is handed on, so it starts anew as with `take_peak_db`. Its highest sample ever stays.
    assert_eq!(meter.take_peak_db(0), f32::NEG_INFINITY);
    assert_eq!(
        meter.max_peak_db(0).to_bits(),
        twin.max_peak_db(0).to_bits()
    );
}

#[test]
fn the_size_of_the_blocks_changes_nothing() {
    let mut numbers = Lcg(3);
    let sound: Vec<f32> = (0..20_000).map(|_| 0.5 * numbers.sample()).collect();
    let read = |size: usize| {
        let (writer, reader) = level_link();
        let mut meter = LevelMeter::new(44_100, 1, LevelConfig::DEFAULT).unwrap();
        for block in sound.chunks(size) {
            meter.process(&[block]).unwrap();
            meter.write_to(&writer);
        }
        (reader.take_peak(0).to_bits(), reader.rms(0).to_bits())
    };
    let whole = read(sound.len());
    assert!(f32::from_bits(whole.0) > 0.49 && f32::from_bits(whole.1) > 0.2);
    for size in [1, 7, 64, 128, 480, 4_096] {
        assert_eq!(read(size), whole, "blocks of {size}");
    }
}

/// One thread writes spikes, each once and each higher than all before it, with lower levels in between. The other
/// takes as fast as it can. Every spike must arrive, and arrive once: none lost and none given twice.
///
/// On a machine with one free core the threads take turns and few spikes are written in the time. Then the test
/// says less, but what it says still holds.
///
/// Not in a browser: wasm32 has no threads here (a spawn there aborts the program), so on the web this is not
/// tested, and the other tests of this file are.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn between_two_threads_every_peak_arrives_once() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering, fence};
    use std::time::{Duration, Instant};

    const SPIKES: usize = 50_000;
    const NOT_DONE: usize = usize::MAX;
    let (writer, reader) = level_link();
    let takes = Arc::new(AtomicU64::new(0));
    let written = Arc::new(AtomicUsize::new(NOT_DONE));

    let measures = {
        let (takes, written) = (Arc::clone(&takes), Arc::clone(&written));
        std::thread::spawn(move || {
            let (began, mut numbers, mut spikes) = (Instant::now(), Lcg(5), 0);
            while spikes < SPIKES && began.elapsed() < Duration::from_secs(10) {
                // Lower levels first, a different number of them each time, so that the spike comes at any moment
                // of the other thread's work.
                for _ in 0..numbers.next() % 64 {
                    writer.peak(0, 0.25);
                }
                // 1, 2, 3 ...: whole numbers, so each is exact.
                spikes += 1;
                writer.peak(0, spikes as f32);
                // Lower levels again until the other thread has finished two takes. The second of them began after
                // the spike was written, so the spike has been taken before the next one is written.
                //
                // That "after" is this test's own, not the link's: each thread writes its own number (here the
                // spike, there the count of takes) and then reads the other's, and without a full fence between
                // the two both may miss each other (the classic store and load pattern). On x86 the read, change
                // and write of one number is itself such a fence, on ARM it is not, so the test puts one here.
                fence(Ordering::SeqCst);
                let seen = takes.load(Ordering::Acquire);
                while takes.load(Ordering::Acquire) < seen + 2 {
                    writer.peak(0, 0.25);
                    std::hint::spin_loop();
                }
            }
            written.store(spikes, Ordering::Release);
        })
    };

    let mut arrived = vec![0u32; SPIKES + 1];
    let take = |arrived: &mut Vec<u32>| {
        let peak = reader.take_peak(0);
        if peak >= 1.0 {
            arrived[peak as usize] += 1;
        }
    };
    while written.load(Ordering::Acquire) == NOT_DONE {
        take(&mut arrived);
        takes.fetch_add(1, Ordering::Release);
        // The other half of the fence in the writing thread: the next take begins after this count can be seen.
        fence(Ordering::SeqCst);
    }
    measures.join().unwrap();
    take(&mut arrived);

    let written = written.load(Ordering::Acquire);
    assert!(written >= 1, "no spike was written");
    let lost = arrived[1..=written]
        .iter()
        .filter(|times| **times == 0)
        .count();
    let twice = arrived[1..].iter().filter(|times| **times > 1).count();
    assert_eq!((lost, twice), (0, 0), "of {written} spikes");
}
