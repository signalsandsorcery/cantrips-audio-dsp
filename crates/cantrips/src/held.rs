//! The keys a hand holds down, and when the note of each ends.
//!
//! A quick tap goes down and up in the same moment, and a busy page or a phone hands both to the audio side in one block. The
//! note would end where it begins, and nobody would hear it. [`Held`] keeps a note going for at least 20 ms, however short the
//! tap was. It makes no sound itself, so it goes with a [`Pool`](crate::sampler::Pool) and with any other instrument.
//!
//! It is for the sampler and for an instrument of your own. An `Instrument` of the synth kit, `cantrips-synth`, has the
//! same rule built in and needs no `Held`.
//!
//! ```
//! use cantrips::held::Held;
//!
//! let mut held = Held::new(48_000);
//! // Key 60 goes down and up at once, on frame 1000. 7 is the note that the instrument began for it.
//! assert_eq!(held.down(60, 7, 1_000), None);
//! held.up(60, 1_000);
//! // In the block of 256 frames that begins on frame 1792, the note ends on frame 168 of it: after 20 ms.
//! let ended: Vec<_> = held.over(1_792, 256).collect();
//! assert_eq!(ended, [(7, 168)]);
//! ```
//!
//! Call it on the audio side, with the frame that the block begins with. It has a fixed size and asks for no memory.

/// How many keys there are. As in MIDI, they are numbered from 0 to 127.
pub const KEYS: usize = 128;

/// The keys that are down, and those that were let go and still sound. `N` is what the instrument knows a note by: a
/// number, or a [`NoteId`](crate::sampler::NoteId).
#[derive(Clone, Debug)]
pub struct Held<N> {
    keys: [Option<Key<N>>; KEYS],
    least: u64,
}

#[derive(Clone, Copy, Debug)]
struct Key<N> {
    note: N,
    /// The frame it went down on, and the one its note ends on, once it is let go.
    from: u64,
    until: Option<u64>,
}

impl<N: Copy> Held<N> {
    /// No key is down. A note will last at least 20 ms.
    pub fn new(sample_rate: u32) -> Held<N> {
        Held::at_least(sample_rate as usize / 50)
    }

    /// The same, and a note will last at least this many frames.
    pub fn at_least(frames: usize) -> Held<N> {
        Held {
            keys: [None; KEYS],
            least: frames as u64,
        }
    }

    /// A key goes down on frame `now`, and `note` begins. If a note of the same key still sounds, it is what comes back:
    /// end it now. A key above 127 counts as 127.
    #[must_use = "the note that was there before has to end"]
    pub fn down(&mut self, key: u8, note: N, now: u64) -> Option<N> {
        let key = self.key(key).replace(Key {
            note,
            from: now,
            until: None,
        });
        key.map(|key| key.note)
    }

    /// A key goes up on frame `now`. Its note ends then, or when its least time is over. A key that is not down stays as it
    /// is.
    pub fn up(&mut self, key: u8, now: u64) {
        let least = self.least;
        if let Some(key) = self.key(key)
            && key.until.is_none()
        {
            key.until = Some(now.max(key.from.saturating_add(least)));
        }
    }

    /// The notes that end in the block of `frames` frames that begins on frame `now`, each with its frame in the block. They
    /// come in the order in which they end, and of two that end together the lower key comes first.
    pub fn over(&mut self, now: u64, frames: usize) -> impl Iterator<Item = (N, usize)> {
        let end = now.saturating_add(frames as u64);
        core::iter::from_fn(move || {
            let next = (self.keys.iter_mut())
                .filter(|key| ends(key).is_some_and(|until| until < end))
                .min_by_key(|key| ends(key))?;
            let key = next.take()?;
            let until = key.until?;
            Some((key.note, until.saturating_sub(now) as usize))
        })
    }

    fn key(&mut self, key: u8) -> &mut Option<Key<N>> {
        &mut self.keys[usize::from(key).min(KEYS - 1)]
    }
}

fn ends<N>(key: &Option<Key<N>>) -> Option<u64> {
    key.as_ref().and_then(|key| key.until)
}
