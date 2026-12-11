//! Owner-local capture/retirement protocol. Save does no transport work.
use super::{Fault, Joined, Result};
use crate::{
    pcm,
    settings::audio::{AudioCapture, AudioSession, AudioSettings},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Opening,
    Playing,
    Pausing,
    Paused,
    Stopping,
    Ended,
    Failed,
    Closing,
    Closed,
}
#[derive(Clone, Copy, Debug)]
pub struct Intent {
    pub command: u64,
    pub track: u64,
    pub source_frame: u64,
    pub capture: AudioCapture,
}
pub struct Owner {
    audio: AudioSession,
    state: State,
    sequence: u64,
    pending: Option<Intent>,
    pending_resume: bool,
    active: Option<Intent>,
    active_identity: Option<pcm::Identity>,
    setup_running: bool,
    setup: Option<Intent>,
    consumed: Option<(u64, u64)>,
    // Stop resets the control origin while retaining actual consumed diagnostics.
    resume_origin_reset: bool,
    retiring: bool,
    fatal: bool,
}
impl Owner {
    pub fn new(saved: AudioSettings) -> std::io::Result<Self> {
        Ok(Self {
            audio: AudioSession::new(saved)?,
            state: State::Stopped,
            sequence: 0,
            pending: None,
            pending_resume: false,
            active: None,
            active_identity: None,
            setup_running: false,
            setup: None,
            consumed: None,
            resume_origin_reset: false,
            retiring: false,
            fatal: false,
        })
    }
    pub fn audio(&self) -> &AudioSession {
        &self.audio
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn save_acknowledged(&mut self, saved: AudioSettings) -> std::io::Result<()> {
        self.audio.acknowledge_saved(saved)
    }
    /// Returns a command/settings receipt. Only take_setup supplies an
    /// executable target after matching retirement, including queued Resume.
    pub fn explicit(&mut self, track: u64, resume: bool) -> Result<Intent> {
        if self.fatal || matches!(self.state, State::Closing | State::Closed) || track == 0 {
            return Err(Fault::InvalidRequest);
        }
        let sequence = self.sequence.checked_add(1).ok_or(Fault::InvalidRequest)?;
        // A matching active owner still owns the authoritative consumed cursor.
        // Capture command/settings now, resolve its target only after retirement.
        let matching_active = self.active.is_some_and(|a| a.track == track);
        let deferred_resume = resume && matching_active && !self.resume_origin_reset;
        let target = if resume && matching_active {
            0
        } else if resume {
            self.consumed
                .filter(|(id, _)| *id == track)
                .ok_or(Fault::InvalidRequest)?
                .1
        } else {
            0
        };
        let capture = self
            .audio
            .begin_explicit()
            .map_err(|_| Fault::InvalidRequest)?;
        let intent = Intent {
            command: sequence,
            track,
            source_frame: if resume && self.resume_origin_reset {
                0
            } else {
                target
            },
            capture,
        };
        self.sequence = sequence;
        self.pending = Some(intent);
        self.pending_resume = deferred_resume;
        self.state = if self.active.is_some() || self.setup_running || self.retiring {
            self.retiring = true;
            State::Stopping
        } else {
            State::Opening
        };
        Ok(intent)
    }
    /// Only after old original owners actually join. One pending intent coalesces.
    pub fn take_setup(&mut self) -> Option<Intent> {
        if self.retiring || self.fatal || self.setup_running {
            None
        } else {
            let next = self.pending.take();
            self.setup_running = next.is_some();
            self.setup = next;
            next
        }
    }
    pub fn applied(&mut self, intent: Intent, identity: pcm::Identity) -> Result<()> {
        if self.setup.is_none_or(|setup| {
            setup.command != intent.command
                || setup.track != intent.track
                || setup.source_frame != intent.source_frame
                || setup.capture.settings() != intent.capture.settings()
        }) || intent.command != self.sequence
            || self.retiring
            || self.fatal
            || identity.settings_revision != intent.capture.settings().revision
        {
            return Err(Fault::InvalidRequest);
        }
        self.audio
            .acknowledge_applied(intent.capture)
            .map_err(|_| Fault::InvalidRequest)?;
        self.active = Some(intent);
        self.active_identity = Some(identity);
        self.resume_origin_reset = false;
        self.state = State::Playing;
        Ok(())
    }
    pub fn pause(&mut self) -> Result<()> {
        if self.active.is_none() {
            return Err(Fault::InvalidRequest);
        }
        self.sequence = self.sequence.checked_add(1).ok_or(Fault::InvalidRequest)?;
        self.pending = None;
        self.pending_resume = false;
        self.retiring = true;
        self.state = State::Pausing;
        Ok(())
    }
    pub fn stop(&mut self) -> Result<()> {
        self.sequence = self.sequence.checked_add(1).ok_or(Fault::InvalidRequest)?;
        self.pending = None;
        self.pending_resume = false;
        self.resume_origin_reset = true;
        self.retiring = self.active.is_some() || self.setup_running;
        self.state = if self.retiring {
            State::Stopping
        } else {
            State::Stopped
        };
        self.audio.stop().map_err(|_| Fault::InvalidRequest)
    }
    pub fn joined(&mut self, report: &Joined) {
        if let Some(active) = self.active.take() {
            if report.cursor.identity == self.active_identity && report.cursor.identity.is_some() {
                self.consumed = Some((active.track, report.cursor.source_frame));
                if self.pending_resume
                    && let Some(pending) = &mut self.pending
                {
                    if pending.track == active.track {
                        pending.source_frame = report.cursor.source_frame;
                        self.pending_resume = false;
                    } else {
                        self.fatal = true;
                    }
                }
            } else if report.cursor.identity.is_some() {
                self.fatal = true;
            }
        }
        self.active_identity = None;
        self.setup_running = false;
        self.setup = None;
        self.retiring = false;
        if self.pending_resume || self.fatal || !report.reusable() {
            self.fatal = true;
            self.pending = None;
            self.pending_resume = false;
            self.state = State::Failed;
            return;
        }
        self.state = if self.pending.is_some() {
            State::Opening
        } else if self.state == State::Pausing {
            State::Paused
        } else if report.cursor.ended {
            State::Ended
        } else {
            State::Stopped
        };
    }
    pub fn setup_failed(&mut self, intent: Intent, report: &Joined) {
        self.joined(report);
        if intent.command == self.sequence && !self.fatal {
            self.state = if self.consumed.is_some() {
                State::Paused
            } else {
                State::Stopped
            };
        }
    }
    pub fn consumed(&self) -> Option<(u64, u64)> {
        self.consumed
    }
}
