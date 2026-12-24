//! Step 2: an envelope. A note with a beginning and an end.
//!
//! `cargo run -p cantrips-synth --example step2_envelope`

use cantrips_synth::{Envelope, Oscillator, Shape, hz};

pub fn main() {
    let rate = 48_000;
    let mut osc = Oscillator::new(rate, Shape::Saw);
    let mut env = Envelope::new(rate);
    env.set(0.01, 0.3, 0.5, 0.4); // attack, decay, sustain, release: seconds, seconds, a level, seconds

    let mut sound = vec![0.0f32; 2 * rate as usize];
    env.gate(true); // key down
    for (n, sample) in sound.iter_mut().enumerate() {
        if n == rate as usize {
            env.gate(false); // key up, after one second
        }
        *sample = osc.tick(hz(57.0)) * env.tick();
    }

    let loudest = |from: f32, to: f32| {
        let part = &sound[(from * rate as f32) as usize..(to * rate as f32) as usize];
        part.iter().fold(0.0f32, |peak, x| peak.max(x.abs()))
    };
    println!(
        "the first 20 ms:            up to {:.2} (the attack takes 10 ms)",
        loudest(0.0, 0.02)
    );
    println!(
        "held, 0.9 to 1.0 s:         up to {:.2} (the sustain level is 0.5)",
        loudest(0.9, 1.0)
    );
    println!(
        "0.4 s after the key went up: up to {:.4} (60 dB down)",
        loudest(1.4, 1.41)
    );
    println!(
        "the last tenth of a second: up to {:.1} (silence), envelope idle: {}",
        loudest(1.9, 2.0),
        env.is_idle()
    );
    assert!(loudest(0.0, 0.02) > 0.9);
    assert!((loudest(0.9, 1.0) - 0.5).abs() < 0.01);
    assert!(loudest(1.4, 1.41) < 0.001);
    assert!(loudest(1.9, 2.0) == 0.0 && env.is_idle());
}
