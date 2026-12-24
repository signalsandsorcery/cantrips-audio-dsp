# Notes for agents and contributors

Small audio processors over plain buffers: gain, pan, meters, filters, compressor, limiter and sampler. Two crates: `cantrips`, and `cantrips-synth`, a kit for building a synthesizer, which depends on `cantrips` only.

Read [README.md](README.md) first: it says what exists today and what is planned. Do not use or document a planned API.

## Rules

- **The audio callback never allocates, frees, locks, waits or makes a system call.** Build what it needs beforehand and hand it over.
- **Unsafe code is denied** in the crate. An exception needs its own `allow` and a safety comment.
- **Bad input is silence.** NaN and infinity never leave a processor.
- **A change comes with the test that fails without it.**

## Before you push

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo test --workspace --locked --no-fail-fast
cargo test --workspace --locked --no-fail-fast --features cantrips/portable-math
```

These are the commands of [the CI workflow](.github/workflows/ci.yml). `rust-toolchain.toml` pins the Rust version, and `rustup` installs it on first use.

The same tests run in Chrome, with the target `wasm32-unknown-unknown` installed:

```sh
node tools/web-test.mjs --locked --lib --tests --features portable-math
```
