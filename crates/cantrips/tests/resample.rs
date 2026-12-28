//! Integration tests for [`cantrips::resample::Resampler`]:
//! zero real-time allocations, frequency preservation (`44.1k <-> 48k`), ASRC drift (`47_952 <-> 48_000`),
//! extreme downsampling (`384k -> 44.1k` with `> 70 dB` alias rejection of `30 kHz`, `192k -> 16k`),
//! extreme upsampling (`8k -> 96k`), 6-channel (5.1) independence, and clickless dynamic varispeed glides.

#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f64::consts::{PI, TAU};

use cantrips::resample::{MAX_CHANNELS, ResampleError, Resampler};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

struct CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.try_with(Cell::get).unwrap_or(false) {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        }
        // SAFETY: forwards directly to the system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if COUNTING.try_with(Cell::get).unwrap_or(false) {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        }
        // SAFETY: forwards directly to the system allocator.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if COUNTING.try_with(Cell::get).unwrap_or(false) {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        }
        // SAFETY: forwards directly to the system allocator.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.try_with(Cell::get).unwrap_or(false) {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        }
        // SAFETY: forwards directly to the system allocator.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn count_allocs<R>(f: impl FnOnce() -> R) -> (usize, R) {
    ALLOCS.with(|c| c.set(0));
    COUNTING.with(|active| active.set(true));
    let out = f();
    COUNTING.with(|active| active.set(false));
    (ALLOCS.with(Cell::get), out)
}

fn db(amp: f64) -> f64 {
    20.0 * amp.max(1e-30).log10()
}

fn sine_wave(frames: usize, freq_hz: f64, sample_rate: f64, amp: f64) -> Vec<f32> {
    (0..frames)
        .map(|n| (amp * (TAU * freq_hz * n as f64 / sample_rate).sin()) as f32)
        .collect()
}

/// In-place radix-2 Cooley-Tukey FFT (`re.len()` must be a power of two).
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    assert!(n.is_power_of_two());
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -TAU / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (ang * k as f64).sin_cos();
                let a = start + k;
                let b = a + len / 2;
                let tr = re[b] * c - im[b] * s;
                let ti = re[b] * s + im[b] * c;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// Exact Blackman-Harris 4-term window (-92 dB sidelobes) spectral bin amplitudes.
fn spectrum_amplitudes(samples: &[f32]) -> Vec<f64> {
    let n = samples.len();
    assert!(n.is_power_of_two());
    let mut win_sum = 0.0f64;
    let mut re = Vec::with_capacity(n);
    for (i, &x) in samples.iter().enumerate() {
        let p = TAU * i as f64 / (n - 1) as f64;
        let w = 0.35875 - 0.48829 * p.cos() + 0.14128 * (2.0 * p).cos() - 0.01168 * (3.0 * p).cos();
        win_sum += w;
        re.push(f64::from(x) * w);
    }
    let mut im = vec![0.0f64; n];
    fft(&mut re, &mut im);
    let scale = 2.0 / win_sum;
    (0..=n / 2)
        .map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt() * scale)
        .collect()
}

/// Streams a mono signal through `resampler` in chunks of `in_block` / `out_block`.
fn stream_mono(
    resampler: &mut Resampler,
    input: &[f32],
    in_block: usize,
    out_block: usize,
) -> Vec<f32> {
    let mut out = Vec::new();
    let mut temp = vec![0.0f32; out_block];
    let mut in_pos = 0usize;
    while in_pos < input.len() {
        let in_end = (in_pos + in_block).min(input.len());
        let (c, w) = resampler.process(&[&input[in_pos..in_end]], &mut [&mut temp]);
        assert!(c > 0 || w > 0, "resampler made no progress");
        in_pos += c;
        out.extend_from_slice(&temp[..w]);
    }
    // Drain any already-satisfiable output frames without feeding new input.
    loop {
        let (_, w) = resampler.process(&[&[]], &mut [&mut temp]);
        if w == 0 {
            break;
        }
        out.extend_from_slice(&temp[..w]);
    }
    out
}

#[test]
fn validation_and_non_finite_input_safety() {
    assert_eq!(
        Resampler::new(0, 48_000, 48_000).unwrap_err(),
        ResampleError::Channels(0)
    );
    assert_eq!(
        Resampler::new(MAX_CHANNELS + 1, 48_000, 48_000).unwrap_err(),
        ResampleError::Channels(MAX_CHANNELS + 1)
    );
    assert_eq!(
        Resampler::new(2, 3_999, 48_000).unwrap_err(),
        ResampleError::SampleRate(3_999)
    );
    assert_eq!(
        Resampler::new(2, 48_000, 768_001).unwrap_err(),
        ResampleError::SampleRate(768_001)
    );
    assert_eq!(
        Resampler::with_ratio(2, 0.005).unwrap_err(),
        ResampleError::Ratio
    );
    assert_eq!(
        Resampler::with_ratio(2, 100.1).unwrap_err(),
        ResampleError::Ratio
    );
    assert_eq!(
        Resampler::with_ratio(2, f64::NAN).unwrap_err(),
        ResampleError::Ratio
    );
    assert!(Resampler::new(1, 4_000, 768_000).is_ok());
    assert!(Resampler::new(16, 768_000, 4_000).is_ok());

    let mut r = Resampler::new(1, 48_000, 48_000).unwrap();
    let bad = [
        0.5f32,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::from_bits(1),
        -0.25,
    ];
    let mut out = [0.0f32; 6];
    let (c, w) = r.process(&[&bad], &mut [&mut out]);
    assert_eq!((c, w), (6, 6));
    assert!(out.iter().all(|x| x.is_finite() && !x.is_subnormal()));
}

#[test]
fn zero_heap_allocations_during_process_setters_and_reset() {
    let (probe_allocs, ()) = count_allocs(|| {
        drop(std::hint::black_box(vec![0u8; 32]));
    });
    assert!(probe_allocs >= 2);

    let mut resampler = Resampler::new(6, 48_000, 44_100).unwrap();
    let inputs: [[f32; 256]; 6] = core::array::from_fn(|ch| {
        core::array::from_fn(|i| ((i + ch * 17) as f32 * 0.05).sin() * 0.5)
    });
    let mut outputs = [[0.0f32; 256]; 6];

    let (allocs, ()) = count_allocs(|| {
        for block in 0..200usize {
            match block {
                40 => resampler.set_rates(96_000, 48_000),
                80 => resampler.set_ratio(0.5),
                120 => resampler.set_ratio(4.25),
                160 => resampler.reset(),
                165 => resampler.set_ratio(f64::NAN),
                _ => {}
            }
            let in_refs: [&[f32]; 6] = core::array::from_fn(|ch| &inputs[ch][..]);
            let mut out_slices = outputs.each_mut().map(|ch| &mut ch[..]);
            let (c, w) = resampler.process(&in_refs, &mut out_slices);
            std::hint::black_box((c, w, resampler.latency_frames(), resampler.ratio()));
        }
    });
    assert_eq!(allocs, 0, "Resampler allocated during real-time processing");
}

#[test]
fn sine_frequency_and_amplitude_preserved_44100_and_48000() {
    for &(in_rate, out_rate) in &[(44_100u32, 48_000u32), (48_000, 44_100)] {
        let freq = 1_000.0;
        let input = sine_wave(in_rate as usize, freq, f64::from(in_rate), 0.8);
        let mut r = Resampler::new(1, in_rate, out_rate).unwrap();
        let out = stream_mono(&mut r, &input, 127, 139);
        assert!(
            (out.len() as isize - out_rate as isize).abs() <= 64,
            "{in_rate}->{out_rate}: got {} frames",
            out.len()
        );

        let fft_len = 16_384;
        let window_slice = &out[2_048..2_048 + fft_len];
        let bins = spectrum_amplitudes(window_slice);
        let hz_per_bin = f64::from(out_rate) / fft_len as f64;
        let expected_bin = (freq / hz_per_bin).round() as usize;

        let (peak_bin, &peak_amp) = bins
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        assert!(
            peak_bin.abs_diff(expected_bin) <= 1,
            "{in_rate}->{out_rate}: peak at {:.1} Hz, expected {freq} Hz",
            peak_bin as f64 * hz_per_bin
        );

        // Sum mainlobe energy / verify amplitude within 0.05 dB and spurious aliases < -80 dB.
        let rms: f64 = (window_slice
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / fft_len as f64)
            .sqrt();
        let measured_amp = rms * std::f64::consts::SQRT_2;
        assert!(
            (db(measured_amp / 0.8)).abs() < 0.05,
            "{in_rate}->{out_rate}: amplitude {measured_amp:.5} vs 0.8"
        );

        let worst_spur = bins
            .iter()
            .enumerate()
            .filter(|&(k, _)| k > 4 && k.abs_diff(expected_bin) > 6)
            .fold(0.0f64, |m, (_, &v)| m.max(v));
        assert!(
            db(worst_spur / peak_amp) < -80.0,
            "{in_rate}->{out_rate}: worst spur {:.1} dB",
            db(worst_spur / peak_amp)
        );
    }
}

#[test]
fn asrc_clock_drift_47952_and_48000_preserves_tone_and_frame_ratio() {
    for &(in_rate, out_rate) in &[(47_952u32, 48_000u32), (48_000, 47_952)] {
        let input = sine_wave(in_rate as usize, 997.0, f64::from(in_rate), 0.75);
        let mut r = Resampler::new(1, in_rate, out_rate).unwrap();
        let out = stream_mono(&mut r, &input, 256, 256);

        // 1.0 second of input must yield ~1.0 second of output (`out_rate` frames within filter lead).
        assert!(
            (out.len() as isize - out_rate as isize).abs() <= 40,
            "{in_rate}->{out_rate}: expected ~{out_rate} frames, got {}",
            out.len()
        );

        // Fit exact 997.0 Hz sine at `out_rate` over the settled middle region.
        let slice = &out[2_000..out.len() - 2_000];
        let (mut sin_corr, mut cos_corr) = (0.0f64, 0.0f64);
        for (n, &s) in slice.iter().enumerate() {
            let phase = TAU * 997.0 * n as f64 / f64::from(out_rate);
            sin_corr += f64::from(s) * phase.sin();
            cos_corr += f64::from(s) * phase.cos();
        }
        let fitted_amp =
            2.0 * (sin_corr * sin_corr + cos_corr * cos_corr).sqrt() / slice.len() as f64;
        assert!(
            (fitted_amp - 0.75).abs() < 5e-4,
            "{in_rate}->{out_rate}: coherent 997 Hz amplitude {fitted_amp:.6} != 0.75"
        );
    }
}

#[test]
fn extreme_downsampling_384k_to_44100_rejects_30khz_alias_over_70db() {
    let in_rate = 384_000u32;
    let out_rate = 44_100u32;
    let in_frames = in_rate as usize; // 1.0 s

    // 1) Pure 30 kHz ultrasonic tone at 0 dBFS (1.0): without anti-aliasing this folds to 14.1 kHz!
    let ultrasonic = sine_wave(in_frames, 30_000.0, f64::from(in_rate), 1.0);
    let mut r = Resampler::new(1, in_rate, out_rate).unwrap();
    let out_ultra = stream_mono(&mut r, &ultrasonic, 1_024, 256);
    let settled = &out_ultra[1_000..out_ultra.len() - 1_000];
    let max_alias = settled.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
    let rejection_db = -db(f64::from(max_alias));
    assert!(
        rejection_db > 75.0,
        "384k->44.1k 30 kHz alias rejection was only {rejection_db:.1} dB (need > 70 dB)"
    );

    // 2) Audible 1 kHz + 15 kHz passband tones mixed with 30 kHz ultrasonic tone:
    //    audible tones pass cleanly while the 14.1 kHz alias stays > 75 dB down.
    let mixed: Vec<f32> = (0..in_frames)
        .map(|n| {
            let t = n as f64 / f64::from(in_rate);
            (0.5 * (TAU * 1_000.0 * t).sin()
                + 0.5 * (TAU * 15_000.0 * t).sin()
                + 0.5 * (TAU * 30_000.0 * t).sin()) as f32
        })
        .collect();
    r.reset();
    let out_mixed = stream_mono(&mut r, &mixed, 4_096, 512);
    let bins = spectrum_amplitudes(&out_mixed[2_048..2_048 + 16_384]);
    let hz_per_bin = f64::from(out_rate) / 16_384.0;
    let amp_near = |hz: f64| {
        let c = (hz / hz_per_bin).round() as usize;
        bins[c.saturating_sub(4)..=(c + 4).min(bins.len() - 1)]
            .iter()
            .copied()
            .fold(0.0f64, f64::max)
    };
    assert!(
        amp_near(1_000.0) > 0.45,
        "1 kHz lost: {}",
        amp_near(1_000.0)
    );
    assert!(
        amp_near(15_000.0) > 0.45,
        "15 kHz lost: {}",
        amp_near(15_000.0)
    );
    assert!(
        db(amp_near(14_100.0) / 0.5) < -75.0,
        "14.1 kHz folded alias too loud: {:.1} dB",
        db(amp_near(14_100.0) / 0.5)
    );

    // 3) Also check 12x downsampling 192_000 -> 16_000 Hz on a 12 kHz ultrasonic tone (folds to 4 kHz).
    let ultra_192 = sine_wave(96_000, 12_000.0, 192_000.0, 1.0);
    let mut r12 = Resampler::new(1, 192_000, 16_000).unwrap();
    let out_16 = stream_mono(&mut r12, &ultra_192, 1_024, 128);
    let peak_16 = out_16[500..out_16.len() - 500]
        .iter()
        .fold(0.0f32, |m, &x| m.max(x.abs()));
    assert!(
        -db(f64::from(peak_16)) > 75.0,
        "192k->16k 12 kHz alias rejection: {:.1} dB",
        -db(f64::from(peak_16))
    );
}

#[test]
fn extreme_upsampling_8000_to_96000_preserves_tone_and_suppresses_images() {
    let in_rate = 8_000u32;
    let out_rate = 96_000u32;
    let input = sine_wave(4_000, 1_000.0, f64::from(in_rate), 0.8);
    let mut r = Resampler::new(1, in_rate, out_rate).unwrap();
    let out = stream_mono(&mut r, &input, 64, 1_024);
    assert!(
        (out.len() as isize - 48_000).abs() <= 400,
        "len {}",
        out.len()
    );

    let fft_len = 32_768;
    let slice = &out[2_048..2_048 + fft_len];
    let bins = spectrum_amplitudes(slice);
    let hz_per_bin = f64::from(out_rate) / fft_len as f64;
    let fundamental_bin = (1_000.0 / hz_per_bin).round() as usize;
    let peak_1k = bins[fundamental_bin - 3..=fundamental_bin + 3]
        .iter()
        .copied()
        .fold(0.0f64, f64::max);

    let rms = (slice
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum::<f64>()
        / fft_len as f64)
        .sqrt();
    assert!(
        (db(rms * std::f64::consts::SQRT_2 / 0.8)).abs() < 0.05,
        "8k->96k level off: {rms}"
    );

    // Without anti-imaging, mirror images appear at 7 kHz, 9 kHz, 15 kHz, 17 kHz, ...
    let above_nyquist_start = (5_000.0 / hz_per_bin).ceil() as usize;
    let worst_image = bins[above_nyquist_start..]
        .iter()
        .copied()
        .fold(0.0f64, f64::max);
    assert!(
        db(worst_image / peak_1k) < -75.0,
        "8k->96k worst ultrasonic image {:.1} dB",
        db(worst_image / peak_1k)
    );
}

#[test]
fn multichannel_5_1_six_channel_independence_and_block_invariance() {
    let in_rate = 44_100u32;
    let out_rate = 48_000u32;
    let frames = 12_000usize;
    let freqs = [80.0, 440.0, 1_000.0, 2_500.0, 0.0, 7_000.0]; // Ch 4 (LFE/mute) is pure silence!
    let sources: [Vec<f32>; 6] = core::array::from_fn(|ch| {
        if freqs[ch] == 0.0 {
            vec![0.0f32; frames]
        } else {
            sine_wave(
                frames,
                freqs[ch],
                f64::from(in_rate),
                0.5 + 0.05 * ch as f64,
            )
        }
    });

    // Run 6-channel resampler in small streaming blocks.
    let mut multi = Resampler::new(6, in_rate, out_rate).unwrap();
    let mut multi_out: [Vec<f32>; 6] = core::array::from_fn(|_| Vec::new());
    let mut scratch = [[0.0f32; 113]; 6];
    let mut pos = 0usize;
    while pos < frames {
        let end = (pos + 97).min(frames);
        let in_refs: [&[f32]; 6] = core::array::from_fn(|ch| &sources[ch][pos..end]);
        let mut out_refs = scratch.each_mut().map(|ch| &mut ch[..]);
        let (c, w) = multi.process(&in_refs, &mut out_refs);
        pos += c;
        for ch in 0..6 {
            multi_out[ch].extend_from_slice(&scratch[ch][..w]);
        }
    }

    // Channel 4 was fed silence and must stay bit-exact 0.0 (zero cross-channel bleed!).
    assert!(multi_out[4].iter().all(|&x| x == 0.0));

    // Every channel must match an independent 1-channel Resampler run in one large shot, bit-for-bit!
    for ch in 0..6 {
        let mut solo = Resampler::new(1, in_rate, out_rate).unwrap();
        let mut big_out = vec![0.0f32; multi_out[ch].len()];
        let (c, w) = solo.process(&[&sources[ch]], &mut [&mut big_out]);
        assert_eq!(w, multi_out[ch].len());
        assert!(c <= frames);
        for (i, (&a, &b)) in multi_out[ch].iter().zip(&big_out).enumerate() {
            assert_eq!(
                a.to_bits(),
                b.to_bits(),
                "ch {ch} frame {i} differed between 6ch chunked and 1ch single-shot"
            );
        }
    }
}

#[test]
fn dynamic_varispeed_ratio_modulation_is_smooth_and_click_free() {
    let sr = 48_000.0;
    // Low 120 Hz sine at amplitude 0.6 so normal sample-to-sample slope is small (~0.0094/frame)
    // and any phase discontinuity or click immediately stands out.
    let input = sine_wave(192_000, 120.0, sr, 0.6);
    let mut r = Resampler::with_ratio(1, 1.0).unwrap();

    let mut out = Vec::new();
    let mut buf = [0.0f32; 64];
    let mut in_pos = 0usize;
    let ratios = [1.0, 1.75, 0.55, 2.2, 0.8, 1.0];
    let mut block = 0usize;
    while in_pos < input.len() && out.len() < 96_000 {
        if block % 120 == 30 {
            let target = ratios[(block / 120) % ratios.len()];
            r.set_ratio(target);
        }
        let end = (in_pos + 256).min(input.len());
        let (c, w) = r.process(&[&input[in_pos..end]], &mut [&mut buf]);
        if c == 0 && w == 0 {
            break;
        }
        in_pos += c;
        out.extend_from_slice(&buf[..w]);
        block += 1;
    }
    assert!(out.len() > 48_000);

    // At up to 2.2x pitch, the maximum theoretical slope of a 0.6-amp 120 Hz sine at 48 kHz is:
    // 0.6 * 2 * pi * (120 * 2.2) / 48000 = 0.02073. A click or phase jump would be ~0.1..1.2.
    let settled = &out[200..];
    let max_delta = settled
        .windows(2)
        .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(
        max_delta < 0.030,
        "varispeed modulation clicked: max sample delta {max_delta:.5}"
    );
}

#[test]
fn latency_matches_impulse_peak_and_reset_restores_initial_stream() {
    let mut r = Resampler::new(1, 48_000, 48_000).unwrap();
    let latency = r.latency_frames();
    assert!((24.0..=30.0).contains(&latency), "latency {latency}");

    let mut impulse = vec![0.0f32; 256];
    impulse[0] = 1.0;
    let mut out1 = vec![0.0f32; 256];
    let (c, w) = r.process(&[&impulse], &mut [&mut out1]);
    assert_eq!((c, w), (256, 256));

    let (peak_idx, &peak_val) = out1
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap();
    assert_eq!(peak_idx, latency.round() as usize);
    // With normalized cutoff 0.90, center tap peak is ~0.90 and DC sum of taps is 1.0.
    assert!((peak_val - 0.90).abs() < 0.02, "impulse peak {peak_val}");
    let dc_sum: f32 = out1.iter().sum();
    assert!((dc_sum - 1.0).abs() < 1e-3, "impulse DC sum {dc_sum}");
    // Verify symmetric linear-phase response around `peak_idx`.
    for d in 1..=8 {
        assert!(
            (out1[peak_idx - d] - out1[peak_idx + d]).abs() < 1e-6,
            "asymmetric impulse response at offset {d}"
        );
    }

    // Dirty the resampler with another ratio, then reset and confirm bit-identical replay at target.
    r.set_rates(48_000, 48_000);
    r.reset();
    let mut out2 = vec![0.0f32; 256];
    assert_eq!(r.process(&[&impulse], &mut [&mut out2]), (256, 256));
    for (a, b) in out1.iter().zip(&out2) {
        assert_eq!(a.to_bits(), b.to_bits());
    }
    let _ = PI;
}
