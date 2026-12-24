//! Portable, bounded dual-oscillator MIDI synthesizer. No host clock or audio device.
use crate::biquad::{Biquad, BiquadConfig, BiquadMode};

/// Oscillator shape.
#[derive(Clone, Copy)]
pub enum Wave {
    /// Pure fundamental.
    Sine,
    /// Triangle.
    Triangle,
    /// Rising ramp.
    Saw,
    /// Equal duty pulse.
    Square,
}

/// A square, written as a product. `powi` is a call into the system's maths library in some builds, and its
/// last bit can differ from one system to the next.
fn square(x: f32) -> f32 {
    x * x
}

fn edge(p: f32, d: f32) -> f32 {
    if p < d {
        -square(p / d - 1.)
    } else if p > 1. - d {
        square((p - 1.) / d + 1.)
    } else {
        0.
    }
}
impl Wave {
    #[inline(always)]
    fn sample(self, p: f32, d: f32) -> f32 {
        match self {
            Self::Sine => libm::sinf(p * std::f32::consts::TAU),
            Self::Triangle => 1. - 4. * (p - 0.5).abs(),
            Self::Saw => 2. * p - 1. - edge(p, d),
            Self::Square => (if p < 0.5 { 1. } else { -1. }) + edge(p, d) - edge(wrap(p + 0.5), d),
        }
    }
}

/// Per-track patch. Times in seconds, modulation in Hz and cents.
#[derive(Clone, Copy)]
pub struct Patch {
    /// Primary and secondary oscillators.
    pub waves: [Wave; 2],
    /// Secondary pitch offset including octave.
    pub cents: f32,
    /// Secondary level.
    pub mix: f32,
    /// Resonant filter at rest.
    pub filter: BiquadConfig,
    /// Velocity-scaled peak cutoff excursion.
    pub sweep: f32,
    /// Attack, decay, sustain level and release.
    pub adsr: [f32; 4],
    /// Vibrato frequency and depth.
    pub vibrato: [f32; 2],
    /// Output level.
    pub gain: f32,
}

struct Voice {
    id: u32,
    level: f32,
    step: f32,
    phase: [f32; 2],
    age: u64,
    release: Option<(u64, f32)>,
    velocity: f32,
    filter: Biquad,
}

// A chord often has one envelope, LFO and filter sweep for all its keys.
// Reuse only identical control timelines within this render call. Oscillators,
// delay histories and the summation order remain independent per voice.
const WINDOW: usize = 128;
const FILTER_STEP: usize = 32;

#[derive(Clone, Copy)]
struct Sweep {
    hz: f32,
    design: Option<(f32, Biquad)>,
}

impl Sweep {
    // Velocity only affects cutoff and output gain. A humanized chord can
    // still share the envelope and vibrato of notes played at the same frame.
    fn apply(&mut self, voice: &mut Voice, rate: f32, mut filter: BiquadConfig) {
        let velocity = voice.velocity;
        if let Some((cached, design)) = &self.design
            && *cached == velocity
        {
            voice.filter.copy_coefficients(design);
        } else {
            filter.freq_hz += f64::from(self.hz * velocity);
            voice.filter.set_config(rate.into(), filter);
            self.design = Some((velocity, voice.filter));
        }
    }
}

struct Controls {
    levels: [f32; WINDOW],
    vibrato: [f32; WINDOW],
    filters: [Option<Sweep>; WINDOW / FILTER_STEP],
}

impl Controls {
    fn fill(&mut self, voice: &Voice, p: Patch, rate: f32, len: usize) -> usize {
        let [a, d, s, r] = p.adsr;
        for i in 0..len {
            let age = voice.age + i as u64;
            let t = age as f32 / rate;
            let env = if t < a {
                t / a
            } else {
                (1. - (t - a) / d).max(0.)
            };
            self.levels[i] = if let Some((at, level)) = voice.release {
                let x = (age - at) as f32 / (rate * r);
                if x >= 1. {
                    return i;
                }
                level * square(1. - x)
            } else if t < a {
                env
            } else {
                s + (1. - s) * env
            };
            if age.is_multiple_of(FILTER_STEP as u64) {
                self.filters[i / FILTER_STEP] =
                    (t < a + d + FILTER_STEP as f32 / rate).then_some(Sweep {
                        hz: p.sweep * env,
                        design: None,
                    });
            }
            if p.vibrato[1] != 0. {
                self.vibrato[i] = libm::exp2f(
                    libm::sinf(std::f32::consts::TAU * t * p.vibrato[0]) * p.vibrato[1] / 1200.,
                );
            }
        }
        len
    }
}

// Both phase increments and the square-wave offset are at most half a cycle.
#[inline]
fn wrap(p: f32) -> f32 {
    if p >= 1. { p - 1. } else { p }
}

/// Sixteen independent voices. Oldest voice is stolen when full.
pub struct Synth {
    rate: f32,
    patch: Patch,
    ratio: f32,
    voices: Vec<Voice>,
}
impl Synth {
    /// Validate a patch and reserve the complete voice budget before playback.
    pub fn new(rate: u32, p: Patch) -> Option<Self> {
        let [a, d, s, r] = p.adsr;
        if !(8000..=192000).contains(&rate)
            || ![a, d, r].iter().all(|v| (0.0001..=30.).contains(v))
            || ![s, p.mix, p.gain].iter().all(|v| (0.0..=1.).contains(v))
            || !(0.0..=40.).contains(&p.vibrato[0])
            || !(0.0..=200.).contains(&p.vibrato[1])
            || p.cents.abs() > 4800.
            || !p.cents.is_finite()
            || !p.sweep.is_finite()
            || !p.filter.freq_hz.is_finite()
            || !p.filter.q.is_finite()
            || !matches!(
                p.filter.mode,
                BiquadMode::LowPass | BiquadMode::HighPass | BiquadMode::BandPass
            )
        {
            return None;
        }
        Some(Self {
            rate: rate as f32,
            patch: p,
            ratio: libm::exp2f(p.cents / 1200.),
            voices: Vec::with_capacity(16),
        })
    }
    /// Start an independently addressable MIDI note.
    pub fn note_on(&mut self, id: u32, key: u8, velocity: f32) {
        if key > 127 || !(0.0..=1.).contains(&velocity) || velocity == 0. {
            return;
        }
        self.voices.retain(|v| v.id != id);
        if self.voices.len() == 16 {
            self.voices.remove(0);
        }
        self.voices.push(Voice {
            id,
            level: 0.,
            step: 440. * libm::exp2f((key as f32 - 69.) / 12.) / self.rate,
            phase: [0.; 2],
            age: 0,
            release: None,
            velocity,
            filter: Biquad::new(self.rate.into(), self.patch.filter),
        });
    }
    /// Begin release from the current envelope level, including during attack.
    pub fn note_off(&mut self, id: u32) {
        for v in &mut self.voices {
            if v.id == id {
                v.release.get_or_insert((v.age, v.level));
            }
        }
    }
    /// Discard all voices, including release tails.
    pub fn reset(&mut self) {
        self.voices.clear()
    }
    /// Replace the mono output. Hosts split buffers at MIDI event boundaries.
    pub fn render(&mut self, out: &mut [f32]) {
        out.fill(0.);
        if self.voices.is_empty() {
            return;
        }
        let p = self.patch;
        let mut controls = Controls {
            levels: [0.; WINDOW],
            vibrato: [1.; WINDOW],
            filters: [None; WINDOW / FILTER_STEP],
        };
        for block in out.chunks_mut(WINDOW) {
            let mut previous = None;
            let mut len = 0;
            self.voices.retain_mut(|v| {
                let key = (v.age, v.release);
                if previous != Some(key) {
                    len = controls.fill(v, p, self.rate, block.len());
                    previous = Some(key);
                }
                let [mut first_phase, mut second_phase] = v.phase;
                let mut from = 0;
                while from < len {
                    let phase = v.age as usize % FILTER_STEP;
                    if phase == 0
                        && let Some(sweep) = &mut controls.filters[from / FILTER_STEP]
                    {
                        sweep.apply(v, self.rate, p.filter);
                    }
                    let end = (from + FILTER_STEP - phase).min(len);
                    let range = from..end;
                    let levels = &controls.levels[range.clone()];
                    let vibrato = &controls.vibrato[range.clone()];
                    for ((sample, level), lfo) in block[range].iter_mut().zip(levels).zip(vibrato) {
                        let step = v.step * lfo;
                        let mut x = 0.;
                        if step < 0.5 {
                            x = p.waves[0].sample(first_phase, step);
                            first_phase = wrap(first_phase + step);
                        }
                        let second = step * self.ratio;
                        if second < 0.5 {
                            x += p.waves[1].sample(second_phase, second) * p.mix;
                            second_phase = wrap(second_phase + second);
                        }
                        *sample += v.filter.process_sample(x) * level * v.velocity * p.gain * 0.3;
                    }
                    v.age += (end - from) as u64;
                    from = end;
                }
                v.phase = [first_phase, second_phase];
                if len > 0 {
                    v.level = controls.levels[len - 1];
                }
                len == block.len()
            });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn patch() -> Patch {
        Patch {
            waves: [Wave::Sine, Wave::Saw],
            cents: 7.,
            mix: 0.,
            filter: BiquadConfig {
                mode: BiquadMode::LowPass,
                freq_hz: 9000.,
                q: 0.7,
            },
            sweep: 120.,
            adsr: [0.005, 0.02, 0.8, 0.04],
            vibrato: [0., 0.],
            gain: 0.45,
        }
    }
    #[test]
    fn chord_matches_independent_voices_across_filter_and_release_boundaries() {
        for rate in [44100, 48000, 96000] {
            let mut p = patch();
            p.waves = [Wave::Square, Wave::Saw];
            p.vibrato = [4.5, 11.];
            p.mix = 0.35;
            p.sweep = 2500.;
            let mut chord = Synth::new(rate, p).unwrap();
            let mut separate: Vec<_> = (0..16).map(|_| Synth::new(rate, p).unwrap()).collect();
            let attack = |chord: &mut Synth, separate: &mut [Synth], i: usize| {
                let velocity = [0.75, 0.75, 0.4, 1.][i % 4];
                for synth in [chord, &mut separate[i]] {
                    synth.note_on(i as u32, 36 + 3 * i as u8, velocity);
                }
            };
            for i in 0..12 {
                attack(&mut chord, &mut separate, i);
            }
            for (index, n) in [31, 2, 127, 257, 1, 128, 1025, 4097]
                .into_iter()
                .enumerate()
            {
                if index == 1 {
                    for i in 12..16 {
                        attack(&mut chord, &mut separate, i);
                    }
                }
                if index == 2 || index == 5 {
                    for (i, voice) in separate.iter_mut().enumerate() {
                        if i % 3 == 0 || index == 5 {
                            chord.note_off(i as u32);
                            voice.note_off(i as u32);
                        }
                    }
                }
                let mut actual = vec![0.; n];
                let mut expected = vec![0.; n];
                chord.render(&mut actual);
                for synth in &mut separate {
                    let mut solo = vec![0.; n];
                    // Deliberately split the reference at different offsets.
                    for part in solo.chunks_mut(17) {
                        synth.render(part);
                    }
                    for (mix, value) in expected.iter_mut().zip(solo) {
                        *mix += value;
                    }
                }
                assert_eq!(actual, expected, "rate {rate}, block {index}");
            }
            assert!(chord.voices.is_empty());
        }
    }

    #[test]
    fn pitch_release_and_reset() {
        for rate in [44100, 48000] {
            let mut synth = Synth::new(rate, patch()).unwrap();
            synth.note_on(1, 69, 1.);
            let mut buf = vec![0.; rate as usize / 10];
            synth.render(&mut buf);
            assert_eq!(
                buf.windows(2).filter(|s| s[0] <= 0. && s[1] > 0.).count(),
                44
            );
            synth.note_off(1);
            synth.render(&mut buf);
            assert!(buf[rate as usize / 20..].iter().all(|v| *v == 0.));
            for i in 0..20 {
                synth.note_on(i, 60, 0.9);
            }
            assert_eq!(synth.voices.len(), 16);
            synth.reset();
            synth.render(&mut buf);
            assert!(buf.iter().all(|x| *x == 0.));
        }
    }
}
