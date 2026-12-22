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

fn edge(p: f32, d: f32) -> f32 {
    if p < d {
        -(p / d - 1.).powi(2)
    } else if p > 1. - d {
        ((p - 1.) / d + 1.).powi(2)
    } else {
        0.
    }
}
impl Wave {
    fn sample(self, p: f32, d: f32) -> f32 {
        match self {
            Self::Sine => libm::sinf(p * std::f32::consts::TAU),
            Self::Triangle => 1. - 4. * (p - 0.5).abs(),
            Self::Saw => 2. * p - 1. - edge(p, d),
            Self::Square => {
                (if p < 0.5 { 1. } else { -1. }) + edge(p, d) - edge((p + 0.5).fract(), d)
            }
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
        let p = self.patch;
        let [a, d, s, r] = p.adsr;
        let rate = self.rate;
        self.voices.retain_mut(|v| {
            for sample in out.iter_mut() {
                let t = v.age as f32 / rate;
                let env = if t < a {
                    t / a
                } else {
                    (1. - (t - a) / d).max(0.)
                };
                v.level = if let Some((at, level)) = v.release {
                    let x = (v.age - at) as f32 / (rate * r);
                    if x >= 1. {
                        return false;
                    }
                    level * (1. - x).powi(2)
                } else if t < a {
                    env
                } else {
                    s + (1. - s) * env
                };
                if v.age % 32 == 0 && t < a + d + 32. / rate {
                    let mut cfg = p.filter;
                    cfg.freq_hz += f64::from(p.sweep * env * v.velocity);
                    v.filter.set_config(rate.into(), cfg);
                }
                let step = if p.vibrato[1] == 0. {
                    v.step
                } else {
                    v.step
                        * libm::exp2f(
                            libm::sinf(std::f32::consts::TAU * t * p.vibrato[0]) * p.vibrato[1]
                                / 1200.,
                        )
                };
                let mut x = 0.;
                for (i, inc) in [step, step * self.ratio].into_iter().enumerate() {
                    if inc >= 0.5 {
                        continue;
                    }
                    x += p.waves[i].sample(v.phase[i], inc) * if i == 0 { 1. } else { p.mix };
                    v.phase[i] = (v.phase[i] + inc).fract();
                }
                *sample += v.filter.process_sample(x) * v.level * v.velocity * p.gain * 0.3;
                v.age += 1;
            }
            true
        });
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
