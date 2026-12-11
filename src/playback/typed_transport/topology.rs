//! Fixed topology lifecycle counters; no numerical/filter arithmetic here.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TopologyPhase {
    #[default]
    Idle,
    Priming,
    Guard,
    Fade,
    Restore,
    Done,
    FadeOut,
    FadeIn,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TopologyProgress {
    pub revision: Option<contract::DspRevision>,
    pub phase: TopologyPhase,
    pub replayed_frames: u32,
    pub guard_frames: u32,
    pub fade_frames: u32,
    pub restore_frames: u32,
    pub recovery_frames: u32,
    pub fade_out_frames: u32,
    pub fade_in_frames: u32,
}
#[derive(Default)]
pub(super) struct Runtime {
    pub(super) staged: TopologyProgress,
    pub(super) accepted: TopologyProgress,
    pub(super) replay_next: u64,
    pub(super) offset: u32,
    pub(super) total: u32,
    pub(super) suppressed: bool,
    pub(super) guard_curve: Option<processing::eq::GainRampPlan>,
    pub(super) recovery: Option<processing::eq::GainRampPlan>,
    pub(super) recovery_offset: u32,
    pub(super) attenuation: Option<processing::eq::OutputGainRampPlan>,
    pub(super) fade_swap: Option<processing::eq::FadeSwapPlan>,
    pub(super) fade_from: Option<contract::ProcessingMode>,
}
impl Runtime {
    pub(super) fn begin_fade_swap(
        &mut self,
        revision: contract::DspRevision,
        plan: processing::eq::FadeSwapPlan,
        from: Option<contract::ProcessingMode>,
    ) {
        self.begin(revision, 0, plan.leg_frames().get());
        self.staged.phase = TopologyPhase::FadeOut;
        self.attenuation = Some(*plan.fade_out());
        self.fade_swap = Some(plan);
        self.fade_from = from;
    }
    pub(super) fn begin(&mut self, revision: contract::DspRevision, oldest: u64, total: u32) {
        self.staged = TopologyProgress {
            revision: Some(revision),
            phase: TopologyPhase::Priming,
            ..Default::default()
        };
        self.accepted = TopologyProgress {
            revision: Some(revision),
            ..Default::default()
        };
        self.replay_next = oldest;
        self.offset = 0;
        self.total = total;
        self.suppressed = false;
        self.guard_curve = None;
    }
    pub(super) fn processing(&self) -> bool {
        !matches!(self.staged.phase, TopologyPhase::Idle | TopologyPhase::Done)
    }
    pub(super) fn recovering(&self) -> bool {
        self.recovery
            .as_ref()
            .is_some_and(|p| self.recovery_offset < p.total_frames().get())
    }
    pub(super) fn clear(&mut self) {
        self.staged.phase = TopologyPhase::Idle;
        self.offset = 0;
        self.suppressed = false;
        self.attenuation = None;
        self.fade_swap = None;
        self.fade_from = None;
    }
    pub(super) fn frame_limit(&self) -> usize {
        match self.staged.phase {
            TopologyPhase::Guard
            | TopologyPhase::Fade
            | TopologyPhase::Restore
            | TopologyPhase::FadeOut
            | TopologyPhase::FadeIn => (self.total - self.offset) as usize,
            _ => self
                .recovery
                .as_ref()
                .filter(|_| self.recovering())
                .map_or(usize::MAX, |p| {
                    (p.total_frames().get() - self.recovery_offset) as usize
                }),
        }
    }
    pub(super) fn advance(&mut self, frames: usize) {
        let frames = frames as u32;
        let next = match self.staged.phase {
            TopologyPhase::FadeOut => {
                self.staged.fade_out_frames += frames;
                TopologyPhase::FadeIn
            }
            TopologyPhase::FadeIn => {
                self.staged.fade_in_frames += frames;
                TopologyPhase::Done
            }
            TopologyPhase::Guard => {
                self.staged.guard_frames += frames;
                TopologyPhase::Fade
            }
            TopologyPhase::Fade => {
                self.staged.fade_frames += frames;
                TopologyPhase::Restore
            }
            TopologyPhase::Restore => {
                self.staged.restore_frames += frames;
                TopologyPhase::Done
            }
            _ => return,
        };
        self.offset += frames;
        if self.offset == self.total {
            self.offset = 0;
            self.staged.phase = next;
        }
    }
}
