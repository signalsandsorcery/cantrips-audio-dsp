use crate::meter::{LoudnessMeter, MeterError, TruePeakMeter};

/// Measures the loudness and the true peak of a whole recording, to bring it to
/// a target loudness.
///
/// ```
/// use cantrips::analysis::Loudness;
///
/// let quiet: Vec<f32> = (0..96_000).map(|i| 0.05 * (i as f32 * 0.13).sin()).collect();
/// let mut loudness = Loudness::new(48_000, 1)?;
/// loudness.process(&[&quiet])?;
/// // -14 LUFS, with no peak above -1 dBTP.
/// let gain = loudness.finish().gain_to(-14.0, -1.0);
/// let factor = 10.0_f32.powf(gain.db / 20.0);
/// let louder: Vec<f32> = quiet.iter().map(|x| x * factor).collect();
/// # assert!(gain.db > 10.0 && gain.short_db == 0.0 && louder[12] > quiet[12]);
/// # Ok::<(), cantrips::meter::MeterError>(())
/// ```
#[derive(Clone, Debug)]
pub struct Loudness {
    loudness: LoudnessMeter,
    peak: TruePeakMeter,
    channels: usize,
}

impl Loudness {
    /// An analysis of a mono or stereo recording at 4 to 768 kHz.
    ///
    /// # Errors
    /// If the sample rate is out of range, or there are not 1 or 2 channels.
    pub fn new(sample_rate: u32, channels: usize) -> Result<Self, MeterError> {
        Ok(Self {
            loudness: LoudnessMeter::new(sample_rate, channels)?,
            peak: TruePeakMeter::new(sample_rate, channels)?,
            channels,
        })
    }

    /// Reads a block of any length, one slice per channel.
    ///
    /// # Errors
    /// If the channel count is wrong or the lengths differ. Nothing is read.
    pub fn process(&mut self, block: &[&[f32]]) -> Result<(), MeterError> {
        self.loudness.process(block)?;
        self.peak.process(block)
    }

    /// What was measured.
    #[must_use]
    pub fn finish(mut self) -> LoudnessReading {
        // The last peaks between samples are seen a little late.
        let silence = [&[0.0; TruePeakMeter::LATENCY_FRAMES][..]; 2];
        // It cannot fail: `new` made sure there are 1 or 2 channels.
        let _ = self.peak.process(&silence[..self.channels]);
        LoudnessReading {
            integrated_lufs: self.loudness.integrated_lufs(),
            range_lu: self.loudness.range_lu(),
            true_peak_db: (0..self.channels)
                .map(|channel| self.peak.max_peak_db(channel))
                .fold(f32::NEG_INFINITY, f32::max),
        }
    }
}

/// The loudness of a whole recording, from [`Loudness::finish`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoudnessReading {
    /// Integrated loudness (ITU-R BS.1770), in LUFS. Negative infinity if
    /// nothing is louder than -70 LUFS for 400 ms.
    pub integrated_lufs: f32,
    /// Loudness range (EBU Tech 3342), in LU. 0 for less than 3 seconds.
    pub range_lu: f32,
    /// The highest true peak of any channel, in dBTP. Negative infinity for
    /// silence.
    pub true_peak_db: f32,
}

/// One gain for a whole recording, from [`LoudnessReading::gain_to`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoudnessGain {
    /// The gain, in dB.
    pub db: f32,
    /// How far the result stays below the target because of the ceiling, in
    /// dB. 0 if it gets there. More than that needs a limiter.
    pub short_db: f32,
}

impl LoudnessReading {
    /// The gain that brings the recording to `target_lufs`, or as near as it
    /// gets with no true peak above `ceiling_db`. A ceiling of infinity is
    /// none.
    ///
    /// A recording whose loudness could not be measured, such as silence, is
    /// left as it is: 0 dB. So is any recording if the target or the ceiling is
    /// not a number, or the target is not finite.
    #[must_use]
    pub fn gain_to(&self, target_lufs: f32, ceiling_db: f32) -> LoudnessGain {
        let wanted = target_lufs - self.integrated_lufs;
        let most = ceiling_db - self.true_peak_db;
        if !wanted.is_finite() || most.is_nan() || most == f32::NEG_INFINITY {
            return LoudnessGain {
                db: 0.0,
                short_db: 0.0,
            };
        }
        let db = wanted.min(most);
        LoudnessGain {
            db,
            short_db: wanted - db,
        }
    }
}
