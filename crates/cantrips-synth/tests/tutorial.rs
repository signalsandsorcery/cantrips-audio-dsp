//! The tutorial's programs are run here, so that what the tutorial says stays true. Each of them checks its own
//! claims with `assert!`.

#[path = "../examples/step1_oscillator.rs"]
mod step1;
#[path = "../examples/step2_envelope.rs"]
mod step2;
#[path = "../examples/step3_filter.rs"]
mod step3;
#[path = "../examples/step4_modulation.rs"]
mod step4;
#[path = "../examples/step5_voices.rs"]
mod step5;

#[test]
fn step_1_an_oscillator() {
    step1::main();
}

#[test]
fn step_2_an_envelope() {
    step2::main();
}

#[test]
fn step_3_a_filter() {
    step3::main();
}

#[test]
fn step_4_modulation() {
    step4::main();
}

#[test]
fn step_5_voices() {
    step5::main().expect("48 kHz is a sample rate");
}
