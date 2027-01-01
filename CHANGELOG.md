# Changelog

## Unreleased

### Added

- `analysis::Rhythm`: where the sounds of a recording begin, and its tempo from
  60 to 200 BPM.
- `analysis::KeyFinder`: the key of a recording.
- `analysis::Loudness`: the integrated loudness, range and true peak of a
  recording, and the gain that brings it to a target loudness under a ceiling.
- `resample::Resampler`: up to 16 channels from any sample rate to any other,
  or by a ratio that changes while it runs. It does not allocate while it
  runs.
- **`no_std`.** `cantrips` and `cantrips-synth` need only `core` and `alloc`
  without their default feature `std`.
- `cantrips-synth`: `TuningTable` and `Instrument::set_tuning`, for tunings
  other than twelve equal steps.
- `cantrips-synth`: `Instrument::set_note_pitch` and
  `Instrument::set_note_expression` bend one note, or change its level and its
  filter, and leave the others alone.
- `cantrips-synth`: `Instrument::reseed` sets everything back to one start, so
  that the same notes give the same bits again.
- `StereoDelay::with_sample_rate` and `set_sample_rate`.

### Changed

- Sample rates from 4 to 768 kHz are taken. It was 8 to 192 kHz.
- `Reverb`: the damping and the glide of the pre-delay last as long at every
  sample rate as at 48 kHz. At other rates it sounds a little different from
  before.
- The rack's echo does the same for its glides and its damping.
- The sampler keeps out more of what does not belong to the sound when a
  sample is played more than an octave up, or comes from a file at a higher
  rate. Such notes do not have the same samples as before.

### Fixed

- `Lfo`, and the vibrato of `synth`: a slow one no longer stands still or moves
  in steps at a high sample rate or after a long time.

## 0.8.0 (unreleased on crates.io)

### Added

- `rack`: five more effects are ready from `make`, so ten in all:
  `Kind::Equalizer` (a low shelf at 120 Hz, a bell at 1 kHz and a high
  shelf at 6 kHz, each -24 to 24 dB, with knobs for the three frequencies
  and the bell's Q), `Kind::Compressor` (threshold, ratio, attack, release,
  knee and gain), `Kind::Limiter` (ceiling and release; it looks 5 ms
  ahead), `Kind::Reverb` (mix, and decay in seconds) and `Kind::Duck`
  (amount, attack and release). Each is the crate's own effect behind
  numbered knobs.
  No sample leaves the limiter above its ceiling. Neither it nor the
  compressor adds gain of its own: a sound under the ceiling, or under the
  compressor's knee, comes out bit for bit as it went in (from the limiter
  5 ms later), and the compressor's Gain knob starts at 0 dB.
  The compressor's knee is its whole width with the threshold in its
  middle, 0 to 24 dB, and a higher value is held at 24.
  With no key, under a silent key and at Amount 0 the duck changes no bit.
  New, and not judged by ear: the limiter's 5 ms, the duck's numbers, and
  what the compressor and the reverb keep where they start (a hold of
  10 ms; damping 0.35 and 10 ms before the room answers).
- `rack`: a second input. `Rack::process_with_key` hands every effect one
  more sound, the key, frame for frame with the two sides. It is not
  changed. `Effect::process_with_key` is what an effect that listens
  implements; left as it is, it runs `process`, so the effects that do not
  listen give the same bits with a key and without one.
- `rack::Effect::delay`: an effect that delays its sound gives the rack the
  sound that came in, as late as its own. It has a default that does
  nothing, so an effect that does not delay needs no change.

### Changed

- **Breaking:** `rack::Kind::ALL` is a slice, `&'static [Kind]`, with ten
  entries, and no longer an array with its length in its type.
  `for kind in Kind::ALL` now gives references: write
  `for &kind in Kind::ALL`. It can grow from now on without breaking
  anything again.
- `Rack::latency` now counts effects that are switched off too, and bypass
  keeps the time: an effect that delays lets the sound through as late
  while it is off, and its fade mixes two sounds that are in step. So the
  figure changes only when such an effect is put in or taken out. Before,
  it fell when an effect was bypassed, and nothing made up for the delay.
  Putting in, moving or taking out an effect that delays while the rack
  plays also fades over 10 ms between the undelayed sound and the delayed
  sound, with no silence gap and no jump. When it comes in or arrives at
  a new place, it first runs unheard for as long as it delays so its
  buffers hold the sound of now, and then fades in.
  No effect of 0.7.0 delays, so no sound of 0.7.0 changes: the rack of the
  first five gives the same bits as before.

### Fixed

- `Stretch`: slowed down, a note that sounds no longer dips before the
  next note because of that note. What is compared to find a piece's place
  now ends before the next attack where no candidate reaches it. Notes at
  A2 stay within 0.6 dB before the next note at 0.5 and 0.75 times the
  speed, where the worst of sixteen dipped by 9.5 dB. At 0.9 times the
  speed little changes and faster nothing, and under about 125 Hz a dip of
  2 to 7 dB before the worst note remains: at E1 at half the speed it is
  7.3 dB, and was 5.5. A recording that is slowed down does not have the
  same samples as before.

## 0.7.0 (unreleased on crates.io)

### Added

- `meter::level_link`: a level's way from the thread that measures to the
  thread that shows it, with no lock. `LevelMeter::write_to` hands a
  `LevelWriter` each channel's peak and RMS, and a `LevelReader` on another
  thread takes them. No peak is lost and none is given twice: a look gives
  the highest sample since the look before.
- `cantrips-synth`: `Click`, the three sounds of a metronome: a tone of
  25 ms for the first beat of a bar, one for the first beat of a group
  inside it (the fourth eighth of a 6/8 bar), and one for the other beats.
  They are made once at a sample rate and are the same bits on every
  platform, with or without `portable-math`. Each begins and ends on a
  sample that is exactly 0. The sound is new and has not been judged by ear
  yet.
- `math::sinf_everywhere`: the sine that is the same on every platform,
  whatever the feature says, for what is made once before audio starts.
- `cantrips-synth`: three drums, each a voice with a table of controls.
  `Kick` is a sine whose pitch falls to its tune, with the knock of a
  beater. `Snare` is the two tones of its skins and noise for the wires,
  which lasts twice as long as the tones. `Hat` is noise from a high band,
  or six square waves that are out of tune with each other, or a mix. At
  their defaults and full velocity each has its largest sample at about
  half of full level: the kick exactly, the snare and the hat in the middle
  of many hits, since their noise differs from hit to hit. The sounds are
  new and have not been judged by ear yet.
- `cantrips-synth`: `render` plays one note of any voice into two buffers
  before audio starts, for a drum machine or a demo that plays its sounds
  from memory. The samples are those an `Instrument` gives for the note. The
  last one is always exactly 0: a sound that is cut at a length is faded
  out over its last 5 ms.
- `math::PORTABLE` says whether the maths is the pinned portable one, so
  that a test of written-down bits can run where they hold.

### Changed

- `Stretch`: a drum hit that has silence before it is now heard on its exact
  frame at every speed. It was 4 ms early when the recording was slowed down
  and up to 4 ms late when it was sped up. A recording with such hits sounds
  different by that much. `examples/stretch_place.rs` counts for each hit
  whether it is missing, played a second time, or more than 5 ms early or
  late.
- `Stretch`: a stretched recording does not have the same samples as with
  0.6.0. A hit after silence moves, and the three fixes below each lay the
  sound around hits differently. Do not compare files rendered before and
  after. At its own speed and pitch it is still the recording itself, bit
  for bit.
- `cantrips-synth`: a note of an `Instrument` lasts at least 20 ms. A tap
  whose key goes down and up on the same frame was silent with most voices:
  the note ended where it began. Now it ends when it is 20 ms old.
  `Instrument::set_shortest_note` changes the time; 0 gives the old way. A
  tune with notes shorter than 20 ms sounds different by this: set 0 for it.

### Fixed

- `Stretch`: drum hits over a synth bass lost their place at every speed,
  slowed down and sped up. A saw wave has an edge in every turn, and below
  100 Hz each edge was taken for a hit. With the two fixes below alone, of
  116 clicks 60 ms apart over a saw bass at E1, C2, G2 and the two together,
  62 were still played a second time at half the speed and all were far from
  their time, up to 360 ms; at 1.5 times the speed 23 were missing. Tones
  that beat did the same: three plain tones at 220, 277 and 330 Hz. Now a
  hit must also be three times as strong as the strongest 2 ms in the 25 ms
  before it, and what comes again within 25 ms is the sound itself. Clicks,
  drums and kicks over a saw and a square at E1, C2 and G2 (41, 65 and 98
  Hz) are each played once from half the speed to 1.5 times the speed, and
  within 5 ms of their time but for one kick of 56, which is 5.2 ms off.
  Over two saws through a low-pass at each of those notes they are too; over
  the fifth C2 with G2 one click of 29 was 108 ms from its time at half the
  speed. Still wrong: a saw below 41 Hz, whose edges are more than 25 ms
  apart. The known limits say what happens there. 0.6.0 has the fault too. A
  recording with a low bass or a chord in it sounds different by this. All
  hits in these entries are counted with the recording on one side: the
  known limits say how, and what that leaves open.
- `Stretch`: hits close together were played two or three times when the
  recording was slowed down, and the sound ran ahead of its time. At half
  the speed 187 of 240 clicks 40 ms apart were played a second time, 184 of
  190 strokes of a snare roll with a stroke every 50 ms, and 155 of 160
  hi-hats 60 ms apart. The clicks came up to 402 ms early. The stretch plays
  short pieces of the recording that overlap, and a piece laid towards the
  next hit began before the one just heard. In a roll of strokes that ring
  into each other a piece could also begin ahead of its place and go on from
  there. Now each of them is played once and within 5 ms of its time at 0.5
  and 0.7 of the speed, and so are the strokes of a roll with a stroke every
  40 ms. Clicks 50 to 100 ms apart are each played once as well. Hits closer
  than about 35 ms still run ahead: see the known limits.
- `Stretch`: sped up, hits less than about 45 ms apart came more slowly than
  asked: the pieces fell behind their place. At 1.5 times the speed 55 of
  240 clicks 40 ms apart were missing, and the others were up to 312 ms from
  their time. A cut needed a whole fade clear of hits on each side, and
  there was not that much room. Now, at speeds over 1, a hit may lie in the
  first quarter of what fades out or come in the last quarter of what fades
  in. Such a hit is quieter in its first frames: by up to 2 dB in the rolls
  that were measured at 1.2 and 1.5 times the speed, and by up to 4.5 dB for
  a click over a tone. Clicks 40 ms apart and a roll with a stroke every 50
  ms are each played once and within 5 ms at 1.2 and 1.5 times the speed. At
  twice the speed none of them is missing, and 75 of 240 clicks are 5 to 11
  ms from their time. A recording that is sped up does not have the same
  samples as before.
- The module text of `cantrips::stretch` named an author of its method with
  the wrong first letter: it is W. Verhelst and M. Roelands.

### Performance

- `Stretch`: what a call costs, against 0.6.0. These figures were taken
  after 0.7.0 went out, and its own notes do not have them.
  `examples/stretch_cost.rs` of 0.7.0 was run on both versions: calls of
  `process` for a block of 128 frames at 48 kHz, for drum hits over a tone,
  the same hits over a saw bass and the tone alone, at six speeds from 0.5
  to 2. Each figure is the median of five runs on an Apple M1 with little
  else to do (load 1.0 to 1.2). The call that counts for a sound thread is
  the slow one in which a piece begins: here the p99 call.
  The dearest of the eighteen rows got cheaper: hits over a saw bass at
  half the speed, 133 microseconds at 0.6.0 and 99 now, which is 5.0 and
  3.7 % of the block's time. Hits over a saw bass at the other speeds but 1
  are a fifth to a third cheaper too.
  Dearer are all twelve rows over a tone, by 9 to 36 %: the most at half
  the speed, 65 to 88 microseconds with hits and 65 to 83 without. Hits
  over a saw bass at speed 1 are dearer by a half, 52 to 81 microseconds.
  The p99 call of every row of 0.7.0 is under 4 % of the block's time.
  The usual call takes 22 microseconds, 0.8 % of the block, and 12 with
  hits at twice the speed, as it did. Over a saw bass 0.6.0 was shorter
  there: under 1 microsecond at speeds from 1 up and 12 at 0.7. Why was
  not looked into.
  The longest single call of all runs, one among 340 000 for each version,
  took 2.2 ms at 0.6.0 and 1.6 ms at 0.7.0, more than half a block. The
  machine was not set up for sound, so that says little about either.
  Suspected and not measured apart: the search for attacks looks further
  back than it did, and that is what the rows over a tone pay.
- `cantrips-synth`: the oscillator, the filter, the envelope and an
  `Instrument` of 1 and of 16 voices cost what they did before, each
  within 7 %, in the same run. `tests/speed.rs` measures them.

### Known limits

- `Stretch`: a fast roll and a very low bass are not slowed down evenly. A
  roll with hits closer than about 35 ms, or a saw or pad bass note as low
  as C1 (33 Hz) under the drums, runs ahead of its time when it is slowed
  down: up to a third of a second at half the speed, and then it stays
  ahead. No hit is missing. Counted: of 325 clicks 30 ms apart none is
  missing and none is played a second time at half the speed, and all are
  early, the furthest by 324 ms. Over a saw at C1, 14 of 28 kicks are more
  than 5 ms from their time at half the speed, the furthest 329 ms early,
  and 3 of 58 clicks are played a second time. The cause: a piece goes
  straight on where a hit lies in what fades out, so that no hit is played
  twice, and with a hit in every piece the sound plays at its own speed.
  0.6.0 ran ahead further and played half or more of such hits twice. With
  hits 40 ms apart, and over a bass from E1 (41 Hz) up, hits keep their
  time.
- `Stretch`: at twice the speed a roll with a hit every 30 ms loses hits: 45
  of 325 clicks are missing, and others are up to 153 ms from their time. At
  1.5 times the speed none is missing and almost a third are 5 to 10 ms off.
- `Stretch`: a flam keeps its own gap. Two strokes 15 or 25 ms apart stay as
  far apart as they are in the recording when it is slowed down: at half the
  speed the second stroke comes early by about the gap, to within 4 ms. None
  is missing and none is played a second time.
- `Stretch`: how the hits in this file are counted.
  `examples/stretch_place.rs` reads where the samples of each hit went. A
  hit is missing if no place of the output has a quarter of it, played a
  second time if two places 2 ms apart have half of it each, and early or
  late by where the most of it is. That says where the samples went, not
  what an ear makes of them. It is counted with the recording on one side.
  On both sides a recording is twice as loud to the stretch, and where it
  has changes near -60 dB, the tail of a drum or a low tone, some pieces are
  then laid elsewhere: in about one run in twenty of the example's tables,
  which mark those runs.
- `Stretch`: a hit less than 25 ms after another one is an attack only if
  it is three times as strong, about 5 dB.
- `Stretch`: a low note that sounds on does not keep its level. A saw at
  E1 (41 Hz) dips by 1.2 to 3.6 dB, 7 to 50 times a second, from half the
  speed to 1.5 times the speed. No partial is lost. At A1 the dips are
  under 1 dB, and from C2 up there are none.
- `Stretch`: before a new note the one that sounds can dip: for plucked
  saw notes from E1 to A2 by 2 to 10 dB at the worst of sixteen notes, in
  the 120 to 20 ms before the next note. At A2 a dip lasts about 15 ms.
  `cargo run --release -p cantrips --example stretch_bass` measures both,
  and the example `stretch_run_up` this one alone.
- `cantrips-synth`: the click and the three drums are new sounds that
  nobody has judged by ear. The hat's largest sample is about 1.3 dB higher
  at 96 000 Hz than at 48 000 Hz, at the same loudness, and its squares are
  about 2 dB lower at 44 100 Hz than at 96 000 Hz.
- `cantrips-synth` is still 0.1.0 and is not on crates.io.

## 0.6.0 (2026-12-24)

### Added

- A new crate, `cantrips-synth` 0.1.0: a kit for building a synthesizer. Its
  parts are `Oscillator` (sine, triangle, saw and pulse with rounded jumps
  and corners), `Noise`, `Filter` (a state variable filter: low, band and
  high), `Envelope`, `Lfo` and `Glide`. Its frame, `Instrument`, turns one
  `Voice` into an instrument: up to 16 notes, a 5 ms fade when a voice is
  taken away, notes and control changes on exact frames, one-voice playing
  with glide, a table of smoothed controls and a limiter at the end. It
  depends on `cantrips` only. See `crates/cantrips-synth/README.md`.
- A test that pins the output of `cantrips::synth`, which is unchanged.
- `cantrips::eq`: an equaliser of 1 to 8 bands whose settings glide.
- `cantrips::drive`: `Drive`, the rounded clipping of a guitar pedal, with
  drive, tone and level that glide, and with little that folds back.
- `cantrips::clip`: `Clip`, some frames of a recording with a level and fades,
  and `Fade`, straight or with equal power. A clip can be cut anywhere, also inside a fade, and its parts
  sound exactly like the whole.
- `Pool::set_loop` and `Voice::set_loop`, which change or take away the loop of
  a note while it sounds, without a jump.
- `Pool::position` and `Voice::position`: where in its sound a note is.
- `Loop::find`, which moves the end of a loop to where it is heard least and
  sets the crossfade's shape.
- `cantrips::reverb::Reverb`, a stereo reverb with a decay time, damping, a
  pre-delay and a mix. Changed settings glide. Its sound is new and may still
  change.
- `cantrips::analysis`: `Activity`, the spans in which a recording sounds, and
  `Energy`, how strong it is over time from 0 to 1.
- `cantrips::stretch`: `Stretch` plays a recording from half to twice its
  speed and up to an octave lower or higher, each without the other. Both can
  change while it plays. It can jump, and repeat a passage whose end it joins
  to its beginning. Attacks are heard once and at their time. Its memory is
  fixed, and playing allocates nothing.
- `cantrips::held`: `Held` keeps the keys a hand holds down and says on which
  frame each note ends. A tap that goes down and up in one block still
  sounds for 20 ms, or for as long as you say.
- `cantrips::join`: `Join` lets one sound come in for another in the 10 ms
  before a cut, so there is no click and a note on the cut keeps its attack.
  `Stretch` joins its loops with it.
- `cantrips::filter` and `cantrips::lfo`: the synth kit's state variable
  filter (`Filter`, `FilterMode`) and its slow wave (`Lfo`, `LfoShape`) are
  parts of `cantrips` now, so that an effect can use them without the kit.
  The kit hands both on under the names they had, `cantrips_synth::Filter`
  and `cantrips_synth::Lfo`, and their samples are the same bits. The kit
  therefore needs `cantrips` 0.6.0.
- `cantrips::lfo`: `LfoShape::at` gives the wave at any place of its cycle,
  and `Lfo::phase` says where the LFO is. With both, two things move alike
  with one ahead of the other, as the two sides of a tremolo do.
- `cantrips::delay`: `DelayLine`, a delay line that can be read between two
  frames, for delays that move, as in a chorus. It lays a curve through the
  four frames around the place asked for.
- `cantrips::delay`: `StereoDelay::set_ping_pong` sends the repeats from side
  to side. It is off unless asked for, and the delay then gives the bits it
  gave before.
- `cantrips::chorus`: `Chorus`, a stereo chorus with rate, depth, width and
  mix. Two copies of each side move in opposite directions about 12 and 17
  ms, read between the frames of a `DelayLine`. Its settings glide. It is
  new, and nobody has judged it by ear.
- `cantrips::tremolo`: `Tremolo`, a stereo tremolo with rate, depth, shape
  (sine, triangle or square) and pan, which lets the sound swing from side
  to side. The level takes 2 ms for a full swing at the least, so a square
  chops without a click and no setting clicks either. It is new, and nobody
  has judged it by ear.
- `cantrips::rack`: `Rack`, up to sixteen effects in a row with knobs by
  number. An effect can be put in, taken out, moved and switched off while
  it plays: its place fades over 10 ms, and a new order is heard after that
  fade. Nothing is made or dropped while it plays; a removed effect is
  handed back by `take_removed`. Anything that implements `rack::Effect` can
  stand in it, and `rack::make` has five ready: a delay with its time in
  milliseconds, the chorus, a filter with a sweep, the drive with a mix, and
  the tremolo. `rack::Knob` describes a knob: its name, unit, range and
  where it starts.
- `cantrips-synth`: `Instrument::without_limiter`, for an app that adds
  several instruments up and limits the sum. Such an instrument sounds the
  same, bit for bit, where the limiter had nothing to do.
- `cantrips-synth`: `Instrument::taken_away`, the count of notes that were
  taken away to make room for a new one, so that an app can say that more
  keys are played than there are voices.

### Changed

- `cantrips-synth`: `Instrument::new` gives a `Result` and refuses a sample
  rate that is not within 8,000 to 192,000 Hz with `InstrumentError`. It
  brought such a rate into range before, and the instrument was then out of
  tune with nothing to say why. Add a `?` where you make the instrument.
  The parts of a voice (`Oscillator`, `Filter`, `Envelope`, `Lfo`, `Glide`)
  still cannot fail: they trust the rate, which the instrument has checked.
  The crate text of `cantrips` says who checks a sample rate and who trusts
  it.

### Fixed

- `cantrips::synth`: its three squares are products now and no longer `powi`.
  In an unoptimized build for Windows `powi` is a call into the system's
  maths library, and the samples were not the same bits as on other systems.
  There they can change by less than can be heard. On macOS and Linux every
  sample is the same as before.
- `StereoDelay`: a delay time changed while it plays no longer jumps. The old
  time fades into the new one over 512 frames, and a change during a fade
  follows it. Before the first sample and after `reset` a new time holds at
  once, and with an unchanged time every sample is the same as before.
- `StereoDelay`: feedback, damping and mix changed while it plays move to the
  new value over 480 frames, as `Gain` does. With unchanged settings every
  sample is the same as before.

### Documentation

- `cantrips::clip::Clip` says that a fade is at the clip's end, not at the
  sound's, with an example: a clip that is set longer than its sound falls
  over silence, and the sound stops at full level.

## 0.5.0

### Added

- `Pool::fade_out`, which fades one note out by its id over the steal fade,
  from a frame offset into the next block. It also stops a one-shot, which
  ignores `note_off`. It returns `false` and does nothing if the id is not
  pending or sounding.
- `Voice::try_drain_finished` and `Pool::try_drain_finished`, which offer
  finished sources one at a time, in the order of `drain_finished`, to a
  function that can refuse one. A refused source goes back to its place,
  draining stops, and the number moved so far is returned. Nothing is
  allocated or dropped, so the audio thread can move sources into a bounded
  queue that hands a value back when it is full.

Output of the existing calls is bit-identical to 0.4.0.

## 0.4.0

### Added

- A detector option for the compressor, chosen with
  `CompressorConfig::detector`, `Compressor::set_detector` and
  `Compressor::detector`, and the new `DetectorMode` enum
  (`#[non_exhaustive]`):
  - `DetectorMode::Standard`, each curve's own detector as in earlier
    releases, and the default;
  - `DetectorMode::ThresholdGated`, a one-pole pre-stage `p` followed by a
    one-pole follower `e`. The follower uses the attack coefficient while
    `p` is above the threshold and the release coefficient otherwise,
    whether `e` is rising or falling. Its attack and release settings are
    the times to 99 % of a step: the coefficient is
    `1 - 10^(-2 / frames)`. `e` drives either curve unchanged. Hold has no
    effect in this mode.
- The pre-stage coefficient: `CompressorConfig::pre_coefficient`,
  `Compressor::set_pre_coefficient` and `Compressor::pre_coefficient`, a
  per-frame coefficient (not scaled by the sample rate), 1e-6 to 1, default
  0.1. 1 removes the pre-stage. Out-of-range values clamp; NaN keeps the
  current value (the default in a config). Read only by the threshold-gated
  detector.

### Changed

- Switching the detector while playing moves the gain reduction from its
  current value to the new one at the attack rate as it grows and the
  release rate as it shrinks, as a change of curve does.

Output with the standard detector is bit-identical to 0.3.1 at every
setting, in both curves, keyed and unkeyed.

## 0.3.1

### Changed

- Lower floors for the compressor's attack and release, in both curves,
  keyed and unkeyed:
  - attack is now 0.05 to 200 ms (was 0.1 to 200 ms);
  - release is now 0.5 to 2,000 ms (was 10 to 2,000 ms).
- This applies to `CompressorConfig::attack_ms`,
  `CompressorConfig::release_ms`, `Compressor::set_attack_ms` and
  `Compressor::set_release_ms`.
- Values below the new floors clamp to them. NaN keeps the current value
  (the default in a config).
- A value between a new floor and the old one used to clamp up to the old
  floor. It is now kept as given.
- The test that pinned the old floors as clamp values now pins the new ones.
- Under the linear-excess curve, with a release setting under 10 ms, a rise
  is recognised and followed at the attack time whatever the release. While
  a rise may be starting, the detector moves at the slower of the attack and
  10 ms instead of at the short release. Falls still move at the release
  time from their start.
- Under the linear-excess curve, attack settings below 0.1 ms act as 0.1 ms.
  The setting still reads back as given, and the decibel curve uses it as
  given.

### Documented

- Under the linear-excess curve, at attack or release times near or below
  the period of the signal, the detector level, and with it the gain,
  ripples about the mean magnitude while that time is in use.
- Under the linear-excess curve with a release under 10 ms, the steady
  level of tones below a few hundred hertz may settle slightly off the mean
  magnitude.

Output at every setting inside the 0.3.0 ranges is bit-identical to 0.3.0,
in both curves, keyed and unkeyed.

## 0.3.0

### Added

- A second compressor curve, chosen with `CompressorConfig::curve`,
  `Compressor::set_curve` and `Compressor::curve`, and the new `CurveMode`
  enum (`#[non_exhaustive]`):
  - `CurveMode::Decibel`, the curve of earlier releases and the default;
  - `CurveMode::LinearExcess`, which keeps a fraction `k` of the excess over
    the threshold in linear terms: with detector level `d` and threshold `T`
    as amplitudes, the gain is 1 up to `T` and `(T + k * (d - T)) / d`
    above it. Its detector is a rectified average, which settles at a steady
    signal's mean magnitude (`2 / pi` of a sine's peak), rising with the
    attack and falling with the release. Ratio and knee are not used.
- The kept fraction `k`: `CompressorConfig::kept_fraction`,
  `Compressor::set_kept_fraction` and `Compressor::kept_fraction`, 0 to 1,
  default 0.5, read only by the linear-excess curve. Out-of-range values
  clamp; NaN keeps the current value (the default in a config).

### Changed

- Switching the curve while playing, or changing the kept fraction under the
  linear-excess curve, moves the gain reduction from its current value to the
  new one at the attack rate as it grows and the release rate as it shrinks.

Output with the default curve is bit-identical to 0.2.0, keyed and unkeyed.

## 0.2.0

### Added

- Compressor key gain: `CompressorConfig::key_gain_db`,
  `Compressor::set_key_gain_db` and `Compressor::key_gain_db`. It scales the
  side-chain level before detection, -24 to +24 dB, default 0, and ramps over
  20 ms like the other level settings. It has no effect on `process`.
- `CompressorConfig::new`, a `const` constructor returning the defaults.

### Changed

- **Breaking:** `CompressorConfig` is now `#[non_exhaustive]`. Outside the
  crate, build it with `CompressorConfig::new()` (or `Default::default()`)
  and assign the fields; struct literals and `..` updates no longer compile.
  Later settings can then be added without breaking again.

### Documented

- How `process_with_sidechain` reduces a multi-channel key to one detector
  level: each frame, the largest sample magnitude across all key channels,
  with NaN, infinite and magnitudes below 1e-30 counted as 0, then
  multiplied by the key gain. This is the behaviour of 0.1.0.

Output with key gain 0 is bit-identical to 0.1.0, keyed and unkeyed.

## 0.1.0

- First release.
