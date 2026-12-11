//! Current-only audio preferences and future transport capture contract.
//! Nothing here acquires a device, changes gain, or starts a decoder.
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioMode {
    #[default]
    Shared,
    Exclusive,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExclusiveRatePolicy {
    #[default]
    SourceFollow,
    Fixed,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputEncoding {
    #[default]
    Auto,
    Float32,
    Pcm16,
    Pcm24,
    Pcm24In32,
    Pcm32,
    Float64,
}
impl OutputEncoding {
    pub const CHOICES: [Self; 7] = [
        Self::Auto,
        Self::Float32,
        Self::Pcm16,
        Self::Pcm24,
        Self::Pcm24In32,
        Self::Pcm32,
        Self::Float64,
    ];
    pub fn index(self) -> i32 {
        Self::CHOICES.iter().position(|v| *v == self).unwrap() as i32
    }
    pub fn from_index(index: i32) -> Option<Self> {
        usize::try_from(index)
            .ok()
            .and_then(|i| Self::CHOICES.get(i).copied())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioConfig {
    pub mode: AudioMode,
    pub exclusive_encoding: OutputEncoding,
    pub exclusive_rate: ExclusiveRatePolicy,
    /// Retained even in Shared/source-follow mode. Save never probes support.
    pub fixed_rate_hz: u32,
    pub force_f64: bool,
    /// Affects folds only; native multichannel LFE is preserved independently.
    pub include_lfe_in_downmix: bool,
}
impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            mode: AudioMode::Shared,
            exclusive_encoding: OutputEncoding::Auto,
            exclusive_rate: ExclusiveRatePolicy::SourceFollow,
            fixed_rate_hz: 48000,
            force_f64: false,
            include_lfe_in_downmix: false,
        }
    }
}
impl AudioConfig {
    pub fn validate(self) -> io::Result<()> {
        if !kouphonic_pcm_core::sample_rate_supported(self.fixed_rate_hz) {
            return Err(super::invalid(
                "Fixed rate must be an integer from 7350 to 384000 Hz",
            ));
        }
        Ok(())
    }
    /// Setup-only bridge to the reviewed query API. Shared ignores the retained
    /// Exclusive filters and always uses the actual mix tuple. No query is made.
    pub fn negotiation(
        self,
    ) -> io::Result<(
        crate::playback::output_policy::Mode,
        crate::playback::output_policy::Preferences,
    )> {
        use crate::playback::output_policy::{Mode, Preferences, RatePolicy};
        use kouphonic_pcm_core::{Encoding, IncludeLfe, PrecisionPolicy};
        self.validate()?;
        Ok((
            match self.mode {
                AudioMode::Shared => Mode::Shared,
                AudioMode::Exclusive => Mode::Exclusive,
            },
            Preferences {
                rate: match self.exclusive_rate {
                    ExclusiveRatePolicy::SourceFollow => RatePolicy::SourceFollow,
                    ExclusiveRatePolicy::Fixed => RatePolicy::Fixed(self.fixed_rate_hz),
                },
                encoding: match self.exclusive_encoding {
                    OutputEncoding::Auto => None,
                    OutputEncoding::Float32 => Some(Encoding::Float32),
                    OutputEncoding::Float64 => Some(Encoding::Float64),
                    OutputEncoding::Pcm16 => Some(Encoding::Pcm16),
                    OutputEncoding::Pcm24 => Some(Encoding::Pcm24),
                    OutputEncoding::Pcm24In32 => Some(Encoding::Pcm24In32),
                    OutputEncoding::Pcm32 => Some(Encoding::Pcm32),
                },
                precision: if self.force_f64 {
                    PrecisionPolicy::ForceF64
                } else {
                    PrecisionPolicy::Adaptive
                },
                explicit_f64_stage: false,
                include_lfe: if self.include_lfe_in_downmix {
                    IncludeLfe::On
                } else {
                    IncludeLfe::Off
                },
            },
        ))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioSettings {
    pub revision: u64,
    pub config: AudioConfig,
}
impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            revision: 1,
            config: AudioConfig::default(),
        }
    }
}
impl AudioSettings {
    pub fn validate(self) -> io::Result<()> {
        if self.revision == 0 {
            return Err(super::invalid("Audio settings revision must be nonzero"));
        }
        self.config.validate()
    }
    pub fn saved_after(self, previous: Self) -> io::Result<Self> {
        self.validate()?;
        previous.validate()?;
        let revision = if self.config == previous.config {
            previous.revision
        } else {
            previous
                .revision
                .checked_add(1)
                .ok_or_else(|| super::invalid("Audio settings revision exhausted"))?
        };
        Ok(Self {
            revision,
            config: self.config,
        })
    }
}

/// A candidate is an intent, not an active/effective backend diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioCapture {
    sequence: u64,
    settings: AudioSettings,
}
impl AudioCapture {
    pub fn settings(self) -> AudioSettings {
        self.settings
    }
}
/// Owner-local saved/captured state used by the application's live transport.
/// Gain/mute and consumed cursor belong to their existing independent owners.
#[derive(Clone, Debug, Default)]
pub struct AudioSession {
    saved: AudioSettings,
    active: Option<AudioCapture>,
    sequence: u64,
}
impl AudioSession {
    pub fn new(saved: AudioSettings) -> io::Result<Self> {
        saved.validate()?;
        Ok(Self {
            saved,
            ..Default::default()
        })
    }
    pub fn saved(&self) -> AudioSettings {
        self.saved
    }
    pub fn active(&self) -> Option<AudioSettings> {
        self.active.map(|s| s.settings)
    }
    pub fn pending(&self) -> bool {
        self.active() != Some(self.saved)
    }
    /// Call only after durable acknowledgment. Saving does not invalidate an
    /// admitted handoff or mutate captured/active settings.
    pub fn acknowledge_saved(&mut self, saved: AudioSettings) -> io::Result<()> {
        saved.validate()?;
        if saved.revision < self.saved.revision
            || (saved.revision == self.saved.revision && saved != self.saved)
        {
            return Err(super::invalid("Stale audio settings acknowledgment"));
        }
        self.saved = saved;
        Ok(())
    }
    /// Explicit Play/restart or Resume only. Pause keeps active captured state;
    /// the caller reconstructs Resume from its consumed presentation cursor.
    pub fn begin_explicit(&mut self) -> io::Result<AudioCapture> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| super::invalid("Audio capture sequence exhausted"))?;
        Ok(AudioCapture {
            sequence: self.sequence,
            settings: self.saved,
        })
    }
    /// Call only after actual setup/owner success and all transport/source/device
    /// fences. Failure leaves the previous active snapshot and cursor intact.
    pub fn acknowledge_applied(&mut self, capture: AudioCapture) -> io::Result<()> {
        if capture.sequence != self.sequence || capture.sequence == 0 {
            return Err(super::invalid("Superseded audio capture"));
        }
        self.active = Some(capture);
        Ok(())
    }
    pub fn automatic_next(&self) -> Option<AudioSettings> {
        self.active()
    }
    /// Also fences an outstanding explicit setup; never changes saved settings.
    pub fn stop(&mut self) -> io::Result<()> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| super::invalid("Audio capture sequence exhausted"))?;
        self.active = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audio_settings_defaults_validation_and_exact_negotiation_bridge() {
        use crate::playback::output_policy::{Mode, RatePolicy};
        use kouphonic_pcm_core::{Encoding, IncludeLfe, NativeSample, Precision, PrecisionPolicy};
        let mut config = AudioConfig::default();
        assert_eq!(
            (
                config.mode,
                config.exclusive_encoding,
                config.exclusive_rate,
                config.fixed_rate_hz,
                config.force_f64,
                config.include_lfe_in_downmix
            ),
            (
                AudioMode::Shared,
                OutputEncoding::Auto,
                ExclusiveRatePolicy::SourceFollow,
                48000,
                false,
                false
            )
        );
        let (mode, p) = config.negotiation().unwrap();
        assert_eq!(mode, Mode::Shared);
        assert_eq!(p.rate, RatePolicy::SourceFollow);
        assert_eq!(p.encoding, None);
        assert_eq!(p.precision, PrecisionPolicy::Adaptive);
        assert_eq!(p.precision.select(NativeSample::F64, false), Precision::F64);
        for rate in [7350, 7351, 7999, 8000, 384000] {
            config.fixed_rate_hz = rate;
            assert!(config.validate().is_ok());
        }
        for rate in [0, 7349, 384001, u32::MAX] {
            config.fixed_rate_hz = rate;
            assert!(config.negotiation().is_err());
        }
        config.fixed_rate_hz = 44100;
        config.exclusive_rate = ExclusiveRatePolicy::Fixed;
        config.force_f64 = true;
        config.include_lfe_in_downmix = true;
        config.mode = AudioMode::Exclusive;
        for (choice, expected) in OutputEncoding::CHOICES.into_iter().zip([
            None,
            Some(Encoding::Float32),
            Some(Encoding::Pcm16),
            Some(Encoding::Pcm24),
            Some(Encoding::Pcm24In32),
            Some(Encoding::Pcm32),
            Some(Encoding::Float64),
        ]) {
            config.exclusive_encoding = choice;
            let (mode, p) = config.negotiation().unwrap();
            assert_eq!(mode, Mode::Exclusive);
            assert_eq!(p.encoding, expected);
            assert_eq!(p.rate, RatePolicy::Fixed(44100));
            assert_eq!(p.precision, PrecisionPolicy::ForceF64);
            assert_eq!(p.include_lfe, IncludeLfe::On);
            config.mode = AudioMode::Shared;
            assert_eq!(config.negotiation().unwrap().1, p); // retained, ignored by Shared query
            config.mode = AudioMode::Exclusive;
        }
        assert!(OutputEncoding::from_index(-1).is_none());
        assert!(OutputEncoding::from_index(7).is_none());
    }
    #[test]
    fn audio_settings_pending_explicit_resume_next_stop_and_failed_setup_contract() {
        let mut session = AudioSession::default();
        assert!(session.pending());
        assert!(session.active().is_none());
        assert!(session.automatic_next().is_none());
        let first = session.begin_explicit().unwrap();
        assert!(session.active().is_none());
        session.acknowledge_applied(first).unwrap();
        assert!(!session.pending());
        let mut draft = session.saved();
        draft.config.force_f64 = true;
        let saved = draft.saved_after(session.saved()).unwrap();
        assert_eq!(saved.revision, 2);
        session.acknowledge_saved(saved).unwrap();
        assert!(session.pending());
        assert_eq!(session.automatic_next(), Some(first.settings()));
        // Pause retains captured settings. A failed Resume candidate never gets
        // an applied acknowledgment and leaves the previous snapshot intact.
        let failed = session.begin_explicit().unwrap();
        assert_eq!(failed.settings(), saved);
        assert_eq!(session.active(), Some(first.settings()));
        let resume = session.begin_explicit().unwrap();
        assert!(session.acknowledge_applied(failed).is_err());
        session.acknowledge_applied(resume).unwrap();
        assert!(!session.pending());
        assert_eq!(session.automatic_next(), Some(saved));
        session.stop().unwrap();
        assert!(session.active().is_none());
        assert!(session.acknowledge_applied(resume).is_err());
        assert_eq!(session.saved(), saved);
        assert!(session.acknowledge_saved(AudioSettings::default()).is_err());
        assert_eq!(saved.saved_after(saved).unwrap(), saved);
        let mut exhausted = saved;
        exhausted.revision = u64::MAX;
        assert!(AudioSettings::default().saved_after(exhausted).is_err());
    }
}
