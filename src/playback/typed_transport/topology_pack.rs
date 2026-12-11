//! Typed two-bank execution at the actual immutable physical PCM slice.
use super::*;

/// Manually enabled Release-test attribution only. No production layout, timer,
/// allocation or branch is added to the render owner.
#[cfg(test)]
pub(super) mod attribution {
    use std::{cell::Cell, time::Instant};
    pub const REPLAY: usize = 0;
    pub const REPLAY_P: usize = 1;
    pub const ACTIVE: usize = 2;
    pub const CANDIDATE: usize = 3;
    pub const MIX: usize = 4;
    pub const FINAL: usize = 5;
    pub const HISTORY: usize = 6;
    pub const NORMALIZE: usize = 7;
    pub const NAMES: [&str; 8] = [
        "replay_inclusive",
        "replay_P",
        "active_P",
        "candidate_P",
        "mix",
        "output_and_pack",
        "history",
        "input_normalization",
    ];
    #[derive(Clone, Copy, Default)]
    pub struct Sample {
        pub ns: u64,
        pub calls: u64,
        pub frames: u64,
    }
    #[derive(Clone, Copy, Default)]
    struct Trace {
        enabled: bool,
        samples: [Sample; 8],
    }
    thread_local! { static TRACE: Cell<Trace> = const { Cell::new(Trace { enabled: false, samples: [Sample {ns:0,calls:0,frames:0};8] }) }; }
    thread_local! { static REPLAY_RATIO: Cell<Option<(u64,u64)>> = const { Cell::new(None) }; }
    pub fn set_replay_ratio(ratio: Option<(u64, u64)>) {
        REPLAY_RATIO.set(ratio);
    }
    pub fn replay_ratio() -> Option<(u64, u64)> {
        REPLAY_RATIO.get()
    }
    pub fn begin() {
        TRACE.set(Trace {
            enabled: true,
            ..Trace::default()
        });
    }
    pub fn end() -> [Sample; 8] {
        let trace = TRACE.replace(Trace::default());
        trace.samples
    }
    pub struct Span(Option<(Instant, usize, usize)>);
    pub fn span(tag: usize, frames: usize) -> Span {
        Span(TRACE.get().enabled.then(|| (Instant::now(), tag, frames)))
    }
    impl Drop for Span {
        fn drop(&mut self) {
            if let Some((start, tag, frames)) = self.0 {
                let ns = start.elapsed().as_nanos() as u64;
                let mut trace = TRACE.get();
                trace.samples[tag].ns += ns;
                trace.samples[tag].calls += 1;
                trace.samples[tag].frames += frames as u64;
                TRACE.set(trace);
            }
        }
    }
}

// Integer work accounting only. The absolute frame coordinate makes fractional
// quotas telescope across physical splits; no mutable fractional accumulator.
pub(super) fn ratio_allowance(
    start: u64,
    frames: usize,
    numerator: u64,
    denominator: u64,
) -> Result<usize> {
    if denominator == 0
        || u128::from(numerator) > 2 * u128::from(denominator)
        || numerator <= denominator
    {
        return Err(Error::Capacity);
    }
    let end = start.checked_add(frames as u64).ok_or(Error::Capacity)?;
    if u128::from(numerator) == 2 * u128::from(denominator) {
        return frames.checked_mul(2).ok_or(Error::Capacity);
    }
    let before = u128::from(start) * u128::from(numerator) / u128::from(denominator);
    let after = u128::from(end) * u128::from(numerator) / u128::from(denominator);
    usize::try_from(after - before).map_err(|_| Error::Capacity)
}
impl Facade {
    /// Source-qualified f32 work pacing, not a live admission guarantee. Keep
    /// at least4/3 catch-up; unsupported work stays unqualified behind the gate.
    pub(super) fn priming_ratio(&self) -> Result<(u64, u64)> {
        #[cfg(test)]
        if let Some(ratio) = attribution::replay_ratio() {
            return Ok(ratio);
        }
        let Some(old) = self.active.as_ref() else {
            return Ok((2, 1));
        };
        let Some(next) = self.second.as_ref() else {
            return Ok((2, 1));
        };
        if old.compiled.precision() != pcm::Precision::F32
            || next.compiled.precision() != pcm::Precision::F32
        {
            return Ok((2, 1));
        }
        let work = |d: &processing::eq::CompiledDsp| -> Result<u64> {
            u64::from(d.eq_channels().count_ones())
                .checked_mul(d.coefficient_view().len() as u64)
                .ok_or(Error::Capacity)
        };
        let rate = u64::from(next.compiled.rate());
        let candidate = rate
            .checked_mul(work(&next.compiled)?)
            .ok_or(Error::Capacity)?;
        if candidate == 0 {
            return Ok((2, 1));
        }
        let active = rate
            .checked_mul(work(&old.compiled)?)
            .ok_or(Error::Capacity)?;
        let available = 200_704_000u64.saturating_sub(active);
        if u128::from(available) * 3 < u128::from(candidate) * 4 {
            return Ok((2, 1));
        }
        let maximum = candidate.checked_mul(2).ok_or(Error::Capacity)?;
        if available >= maximum {
            return Ok((2, 1));
        }
        Ok((available, candidate))
    }
    pub(super) fn start_guard_recovery(
        &mut self,
        disposition: contract::DspState,
        reason: contract::DspReason,
    ) -> Result<()> {
        let second = self.second.as_ref().ok_or(Error::Invariant)?;
        let transition::Shape::TwoBank { old_restore, .. } =
            &second.selected_transition().ok_or(Error::Invariant)?.shape
        else {
            return Err(Error::Invariant);
        };
        let actual = self.actual_source_placement(false)?;
        let active = self.active.as_mut().ok_or(Error::Invariant)?;
        let template = active
            .source_gain
            .as_ref()
            .map_or(old_restore, |s| &s.normal);
        let ordinary = self.sources.quota.ordinary.load(Ordering::Acquire);
        self.topology.recovery = Some(transition::reanchor(template, &actual, ordinary)?);
        if let Some(source) = active.source_gain.as_mut() {
            source.retarget(&source.normal.clone(), ordinary)?;
        }
        self.topology.recovery_offset = 0;
        let second = self.second.take().ok_or(Error::Invariant)?;
        self.retire(second, disposition, reason);
        self.topology.clear();
        Ok(())
    }
    pub(super) fn record_bypass_history(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
    ) -> Result<()> {
        let meta = slot.meta.ok_or(Error::Invariant)?;
        let Data::I32(values) = &slot.data else {
            return Err(Error::Invariant);
        };
        let pcm::Representation::I32 { valid_bits } = slot.rep else {
            return Err(Error::Invariant);
        };
        let channels = meta.layout.channels();
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(self.window_frames);
            let view = pcm::PcmView::new(
                pcm::Samples::Interleaved(
                    &values[(offset + done) * channels..(offset + done + n) * channels],
                ),
                n,
                meta.layout,
            )?;
            macro_rules! record {
                ($input:expr,$history:expr) => {{
                    pcm::integer_to_float(
                        view,
                        valid_bits,
                        slot.policy,
                        &mut $input[..n * channels],
                    )?;
                    for row in $input[..n * channels].chunks_exact(channels) {
                        let start = self.history_cursor * channels;
                        $history[start..start + channels].copy_from_slice(row);
                        self.history_cursor =
                            (self.history_cursor + 1) % ($history.len() / channels);
                        self.history_frames =
                            (self.history_frames + 1).min($history.len() / channels);
                    }
                }};
            }
            match &mut self.scratch {
                Scratch::F32 { input, history, .. } => record!(input, history),
                Scratch::F64 { input, history, .. } => record!(input, history),
            }
            self.history_total = self
                .history_total
                .checked_add(n as u64)
                .ok_or(Error::Capacity)?;
            done += n;
        }
        Ok(())
    }

    /// Replay at most the caller's fixed budget, in native-width contiguous ring
    /// windows. Never mutates history/input or emits replay samples to output.
    fn replay_topology(&mut self, budget: usize, allow_guard: bool) -> Result<usize> {
        if self.topology.staged.phase != TopologyPhase::Priming || self.topology.suppressed {
            return Ok(0);
        }
        let second = self.second.as_mut().ok_or(Error::Invariant)?;
        let plan = (if second.selected_alternate {
            second.alternate_transition.as_deref()
        } else {
            second.transition.as_deref()
        })
        .ok_or(Error::Invariant)?;
        let transition::Shape::TwoBank { new_guard, .. } = &plan.shape else {
            return Err(Error::Invariant);
        };
        let mut used = 0;
        let mut fault = None;
        macro_rules! replay {
            ($history:expr, $out:expr, $method:ident) => {{
                let channels = second.compiled.channels();
                let capacity = $history.len() / channels;
                if self.history_total.saturating_sub(self.topology.replay_next) > capacity as u64 {
                    fault = Some(DspError::Extent);
                }
                while fault.is_none()
                    && used < budget
                    && self.topology.replay_next < self.history_total
                {
                    let at = (self.topology.replay_next % capacity as u64) as usize;
                    let n = (self.history_total - self.topology.replay_next) as usize;
                    let n = n
                        .min(budget - used)
                        .min(capacity - at)
                        .min(self.window_frames)
                        .min(second.compiled.horizon());
                    #[cfg(test)]
                    let probe = attribution::span(attribution::REPLAY_P, n);
                    let replayed = second.state.$method(
                        &second.compiled,
                        second.source_gain.as_ref().map_or(new_guard, |s| &s.hold),
                        &$history[at * channels..(at + n) * channels],
                        &mut $out[..n * channels],
                    );
                    #[cfg(test)]
                    drop(probe);
                    if let Err(error) = replayed {
                        fault = Some(error);
                        break;
                    }
                    self.topology.replay_next += n as u64;
                    self.topology.staged.replayed_frames += n as u32;
                    used += n;
                }
            }};
        }
        // Disjoint field borrows avoid cloning any descriptor/Arc on render.
        match &mut self.scratch {
            Scratch::F32 {
                history,
                new_output,
                ..
            } => replay!(history, new_output, process_gain_target_f32),
            Scratch::F64 {
                history,
                new_output,
                ..
            } => replay!(history, new_output, process_gain_target_f64),
        }
        if fault.is_some() {
            let rejected = self.second.take().ok_or(Error::Invariant)?;
            self.retire(
                rejected,
                contract::DspState::Rejected,
                contract::DspReason::NumericalFault,
            );
            self.topology.clear();
        } else if allow_guard && self.topology.replay_next == self.history_total {
            let second = self.second.as_ref().ok_or(Error::Invariant)?;
            let transition::Shape::TwoBank { guard_down, .. } =
                &second.selected_transition().ok_or(Error::Invariant)?.shape
            else {
                return Err(Error::Invariant);
            };
            let actual = if let Some(recovery) = &self.topology.recovery {
                recovery
                    .target_at(self.topology.recovery_offset)
                    .map_err(Error::Dsp)?
            } else {
                self.active
                    .as_ref()
                    .ok_or(Error::Invariant)?
                    .compiled
                    .gain_target()
            };
            let curve = transition::reanchor(
                guard_down,
                &actual,
                self.sources.quota.ordinary.load(Ordering::Acquire),
            )?;
            if !self.source_guard()? {
                self.topology.guard_curve = Some(curve);
            }
            self.topology.staged.phase = TopologyPhase::Guard;
            self.topology.offset = 0;
        }
        Ok(used)
    }

    /// Independently admitted banks, zero/reset exchange at the exact zero
    /// sample. One bank per frame; no replay, overlap, allocation or silence hold.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pack_fade_swap(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        out: &mut [u8],
        physical_start: u64,
    ) -> Result<pcm::PackStats> {
        let meta = slot.meta.ok_or(Error::Invariant)?;
        let channels = meta.layout.channels();
        let mut done = 0;
        let mut stats = pcm::PackStats::default();
        while done < frames {
            let phase = self.topology.staged.phase;
            let active = self.active.as_ref().ok_or(Error::Invariant)?;
            let mut n = (frames - done)
                .min(self.window_frames)
                .min(active.compiled.horizon())
                .min(active.source_limit())
                .min(self.output.limit());
            let attenuation = if matches!(phase, TopologyPhase::FadeOut | TopologyPhase::FadeIn) {
                n = n.min(self.topology.frame_limit());
                Some(self.topology.attenuation.ok_or(Error::Invariant)?)
            } else {
                None
            };
            let processing = self.processing_snapshot(physical_start + done as u64)?;
            let range = (offset + done) * channels..(offset + done + n) * channels;
            let count = n * channels;
            let dest = &mut out[done * channels * encoding.bytes()..][..count * encoding.bytes()];
            macro_rules! run {
                ($input:expr,$output:expr,$history:expr,$ty:ty,$variant:ident,$static:ident,$source:ident,$attenuate:ident) => {{
                    let raw: &[$ty] = match &slot.data {
                        Data::$variant(v) => &v[range.clone()],
                        Data::I32(v) => {
                            let pcm::Representation::I32 { valid_bits } = slot.rep else {
                                return Err(Error::Invariant);
                            };
                            pcm::integer_to_float(
                                pcm::PcmView::new(
                                    pcm::Samples::Interleaved(&v[range.clone()]),
                                    n,
                                    meta.layout,
                                )?,
                                valid_bits,
                                slot.policy,
                                &mut $input[..count],
                            )?;
                            &$input[..count]
                        }
                        _ => return Err(Error::Dsp(DspError::Precision)),
                    };
                    let active = self.active.as_mut().ok_or(Error::Invariant)?;
                    if let Some(scalar) = &active.scalar {
                        scalar
                            .$static(raw, &mut $output[..count])
                            .map_err(Error::Dsp)?;
                    } else if let Some(result) = transition::$source(
                        &mut active.source_gain,
                        &active.compiled,
                        &mut active.state,
                        raw,
                        &mut $output[..count],
                    ) {
                        result.map_err(Error::Dsp)?;
                    } else {
                        active
                            .state
                            .$static(&active.compiled, raw, &mut $output[..count])
                            .map_err(Error::Dsp)?;
                    }
                    if let Some(curve) = attenuation {
                        processing::eq::$attenuate(
                            &curve,
                            self.topology.offset,
                            channels,
                            &mut $output[..count],
                        )
                        .map_err(Error::Dsp)?;
                    }
                    output_apply!(
                        self.output,
                        $output,
                        count,
                        channels,
                        n,
                        physical_start + done as u64,
                        $ty,
                        $variant
                    );
                    let final_gain = if self.output.command.is_some() {
                        pcm::Gain::new(1.0, false)?
                    } else {
                        gain
                    };
                    let part = pcm::pack_float(
                        pcm::PcmView::new(
                            pcm::Samples::Interleaved(&$output[..count]),
                            n,
                            meta.layout,
                        )?,
                        encoding,
                        pcm::Gain::new(final_gain.scalar() as $ty, final_gain.muted())?,
                        meta.active_channels,
                        dest,
                    )?;
                    // Keep only native pre-profile history. A fresh bank never
                    // inherits the departing state, inactive/inserted planes.
                    for row in raw.chunks_exact(channels) {
                        let start = self.history_cursor * channels;
                        $history[start..start + channels].copy_from_slice(row);
                        self.history_cursor =
                            (self.history_cursor + 1) % ($history.len() / channels);
                        self.history_frames =
                            (self.history_frames + 1).min($history.len() / channels);
                    }
                    self.history_total = self
                        .history_total
                        .checked_add(n as u64)
                        .ok_or(Error::Capacity)?;
                    part
                }};
            }
            let part = match &mut self.scratch {
                Scratch::F32 {
                    input,
                    output,
                    history,
                    ..
                } => run!(
                    input,
                    output,
                    history,
                    f32,
                    F32,
                    process_f32,
                    source_f32,
                    apply_output_gain_ramp_f32
                ),
                Scratch::F64 {
                    input,
                    output,
                    history,
                    ..
                } => run!(
                    input,
                    output,
                    history,
                    f64,
                    F64,
                    process_f64,
                    source_f64,
                    apply_output_gain_ramp_f64
                ),
            };
            if let Some((binding, stamp)) = processing {
                self.note_processing(
                    meta,
                    offset + done,
                    physical_start + done as u64,
                    n,
                    stamp,
                    binding,
                )?;
            }
            if phase == TopologyPhase::Done {
                self.note_applied(meta, physical_start + done as u64, n)?;
            } else {
                self.topology.advance(n);
                if phase == TopologyPhase::FadeOut
                    && self.topology.staged.phase == TopologyPhase::FadeIn
                {
                    // The last fade-out sample is actual zero. The candidate's
                    // preconstructed zero state is now the only audible bank.
                    let next = self.second.take().ok_or(Error::Invariant)?;
                    let old = self.active.replace(next).ok_or(Error::Invariant)?;
                    self.retire(
                        old,
                        contract::DspState::Superseded,
                        contract::DspReason::Stale,
                    );
                    self.topology.attenuation = Some(
                        *self
                            .topology
                            .fade_swap
                            .as_ref()
                            .ok_or(Error::Invariant)?
                            .fade_in(),
                    );
                    self.adoption = self.adoption.checked_add(1).ok_or(Error::Capacity)?;
                    self.applied = false;
                    self.ramp_offset = 0;
                    self.accepted_ramp_frames = 0;
                }
            }
            stats.samples += part.samples;
            stats.clipped += part.clipped;
            done += n;
        }
        self.staged_frames = self
            .staged_frames
            .checked_add(frames)
            .ok_or(Error::Capacity)?;
        Ok(stats)
    }

    #[allow(clippy::too_many_arguments)] // Same exact slice/fence contract as pack.
    pub(super) fn pack_topology(
        &mut self,
        slot: &Slot,
        offset: usize,
        frames: usize,
        gain: pcm::Gain<f64>,
        encoding: pcm::Encoding,
        out: &mut [u8],
        physical_start: u64,
    ) -> Result<pcm::PackStats> {
        let meta = slot.meta.ok_or(Error::Invariant)?;
        let channels = meta.layout.channels();
        let align = channels * encoding.bytes();
        let mut done = 0;
        let mut stats = pcm::PackStats::default();
        let mut new_only_start = None;
        // Total replay per physical pack <=2x its real frame count. P calls
        // separately obey256-frame scratch and both bank horizons. No wait/read.
        let ratio = self.priming_ratio()?;
        let paced = u128::from(ratio.0) < 2 * u128::from(ratio.1);
        let mut replay_budget = ratio_allowance(physical_start, frames, ratio.0, ratio.1)?;
        while done < frames {
            let mut base = (frames - done)
                .min(self.window_frames)
                .min(self.output.limit());
            if paced {
                base = base
                    .min(
                        self.active
                            .as_ref()
                            .ok_or(Error::Invariant)?
                            .compiled
                            .horizon(),
                    )
                    .min(self.active.as_ref().ok_or(Error::Invariant)?.source_limit())
                    .min(self.topology.frame_limit());
                if let Some(second) = &self.second {
                    base = base
                        .min(second.compiled.horizon())
                        .min(second.source_limit());
                }
            }
            let allowance = replay_budget.min(ratio_allowance(
                physical_start + done as u64,
                base,
                ratio.0,
                ratio.1,
            )?);
            let priming = self.topology.staged.phase == TopologyPhase::Priming;
            let backlog = self
                .history_total
                .checked_sub(self.topology.replay_next)
                .ok_or(Error::Invariant)?;
            let reserve_current = usize::from(
                paced
                    && priming
                    && backlog.checked_add(base as u64).ok_or(Error::Capacity)? <= allowance as u64,
            ) * base;
            #[cfg(test)]
            let probe = attribution::span(attribution::REPLAY, base);
            let used =
                self.replay_topology(allowance - reserve_current, !paced || reserve_current > 0)?;
            #[cfg(test)]
            drop(probe);
            replay_budget -= used;
            if reserve_current > 0 && self.topology.staged.phase == TopologyPhase::Guard {
                replay_budget -= reserve_current;
            }
            let phase = self.topology.staged.phase;
            let processing = self.processing_snapshot(physical_start + done as u64)?;
            let mut n = base
                .min(
                    self.active
                        .as_ref()
                        .ok_or(Error::Invariant)?
                        .compiled
                        .horizon(),
                )
                .min(self.topology.frame_limit());
            n = n.min(self.active.as_ref().ok_or(Error::Invariant)?.source_limit());
            if let Some(second) = &self.second {
                n = n.min(second.compiled.horizon()).min(second.source_limit());
            }
            let prefix = if paced
                && phase == TopologyPhase::Priming
                && self.topology.replay_next == self.history_total
            {
                (allowance - used).min(n)
            } else {
                0
            };
            let range = (offset + done) * channels..(offset + done + n) * channels;
            let count = n * channels;
            let dest = &mut out[done * align..(done + n) * align];
            let mut rejected_first_guard = false;
            let mut rejected_priming = false;
            if phase == TopologyPhase::Done
                && !self
                    .active
                    .as_ref()
                    .ok_or(Error::Invariant)?
                    .source_pending()
            {
                new_only_start.get_or_insert(done);
            }
            macro_rules! process {
                ($input:expr, $output:expr, $old:expr, $new:expr, $history:expr, $ty:ty, $variant:ident,
                 $static:ident, $ramp:ident, $hold:ident, $mix:ident, $source:ident) => {{
                    #[cfg(test)]
                    let normalize_probe = attribution::span(attribution::NORMALIZE, n);
                    let raw: &[$ty] = match &slot.data {
                        Data::$variant(v) => &v[range.clone()],
                        Data::I32(v) => {
                            let pcm::Representation::I32 { valid_bits } = slot.rep else {
                                return Err(Error::Invariant);
                            };
                            pcm::integer_to_float(
                                pcm::PcmView::new(
                                    pcm::Samples::Interleaved(&v[range.clone()]),
                                    n,
                                    meta.layout,
                                )?,
                                valid_bits,
                                slot.policy,
                                &mut $input[..count],
                            )?;
                            &$input[..count]
                        }
                        _ => return Err(Error::Dsp(DspError::Precision)),
                    };
                    #[cfg(test)]
                    drop(normalize_probe);
                    if prefix > 0 {
                        let second = self.second.as_mut().ok_or(Error::Invariant)?;
                        let plan = if second.selected_alternate {
                            second.alternate_transition.as_deref()
                        } else {
                            second.transition.as_deref()
                        }
                        .ok_or(Error::Invariant)?;
                        let transition::Shape::TwoBank { new_guard, .. } = &plan.shape else {
                            return Err(Error::Invariant);
                        };
                        #[cfg(test)]
                        let probe = attribution::span(attribution::REPLAY_P, prefix);
                        let target = second.source_gain.as_ref().map_or(new_guard, |s| &s.hold);
                        let result = second.state.$hold(
                            &second.compiled,
                            target,
                            &raw[..prefix * channels],
                            &mut $new[..prefix * channels],
                        );
                        #[cfg(test)]
                        drop(probe);
                        if result.is_ok() {
                            self.topology.replay_next = self
                                .topology
                                .replay_next
                                .checked_add(prefix as u64)
                                .ok_or(Error::Capacity)?;
                            self.topology.staged.replayed_frames = self
                                .topology
                                .staged
                                .replayed_frames
                                .checked_add(prefix as u32)
                                .ok_or(Error::Capacity)?;
                        } else {
                            rejected_priming = true;
                        }
                        replay_budget -= prefix;
                    }
                    let active = self.active.as_mut().ok_or(Error::Invariant)?;
                    match phase {
                        TopologyPhase::FadeOut | TopologyPhase::FadeIn => {
                            return Err(Error::Invariant);
                        }
                        TopologyPhase::Idle | TopologyPhase::Priming | TopologyPhase::Done => {
                            #[cfg(test)]
                            let _active_probe = attribution::span(attribution::ACTIVE, n);
                            if let Some(result) = transition::$source(
                                &mut active.source_gain,
                                &active.compiled,
                                &mut active.state,
                                raw,
                                &mut $output[..count],
                            ) {
                                result.map_err(Error::Dsp)?;
                                if self.topology.recovering() && phase != TopologyPhase::Done {
                                    self.topology.recovery_offset += n as u32;
                                    self.topology.staged.recovery_frames += n as u32;
                                }
                            } else if self.topology.recovering() && phase != TopologyPhase::Done {
                                let recovery =
                                    self.topology.recovery.as_ref().ok_or(Error::Invariant)?;
                                active
                                    .state
                                    .$ramp(
                                        &active.compiled,
                                        recovery,
                                        self.topology.recovery_offset,
                                        raw,
                                        &mut $output[..count],
                                    )
                                    .map_err(Error::Dsp)?;
                                self.topology.recovery_offset += n as u32;
                                self.topology.staged.recovery_frames += n as u32;
                            } else {
                                active
                                    .state
                                    .$static(&active.compiled, raw, &mut $output[..count])
                                    .map_err(Error::Dsp)?;
                            }
                        }
                        TopologyPhase::Guard | TopologyPhase::Fade | TopologyPhase::Restore => {
                            let second = self.second.as_mut().ok_or(Error::Invariant)?;
                            let plan = if second.selected_alternate {
                                second.alternate_transition.as_deref()
                            } else {
                                second.transition.as_deref()
                            }
                            .ok_or(Error::Invariant)?;
                            let transition::Shape::TwoBank {
                                old_guard,
                                new_guard,
                                mix,
                                restore,
                                old_restore,
                                ..
                            } = &plan.shape
                            else {
                                return Err(Error::Invariant);
                            };
                            if phase == TopologyPhase::Restore {
                                #[cfg(test)]
                                let _candidate_probe = attribution::span(attribution::CANDIDATE, n);
                                if let Some(result) = transition::$source(
                                    &mut second.source_gain,
                                    &second.compiled,
                                    &mut second.state,
                                    raw,
                                    &mut $output[..count],
                                ) {
                                    result.map_err(Error::Dsp)?;
                                } else {
                                    second
                                        .state
                                        .$ramp(
                                            &second.compiled,
                                            restore,
                                            self.topology.offset,
                                            raw,
                                            &mut $output[..count],
                                        )
                                        .map_err(Error::Dsp)?;
                                }
                            } else {
                                #[cfg(test)]
                                let candidate_probe = attribution::span(attribution::CANDIDATE, n);
                                let next = if let Some(result) = transition::$source(
                                    &mut second.source_gain,
                                    &second.compiled,
                                    &mut second.state,
                                    raw,
                                    &mut $new[..count],
                                ) {
                                    result
                                } else {
                                    second.state.$hold(
                                        &second.compiled,
                                        new_guard,
                                        raw,
                                        &mut $new[..count],
                                    )
                                };
                                #[cfg(test)]
                                drop(candidate_probe);
                                if next.is_err() && phase == TopologyPhase::Guard {
                                    #[cfg(test)]
                                    let _active_probe = attribution::span(attribution::ACTIVE, n);
                                    // Candidate remains inaudible. Restore old from
                                    // its actual P placement without resetting state.
                                    rejected_first_guard = true;
                                    let actual = if let Some(source) = &active.source_gain {
                                        source.actual()?
                                    } else {
                                        self.topology
                                            .guard_curve
                                            .as_ref()
                                            .ok_or(Error::Invariant)?
                                            .target_at(self.topology.offset)
                                            .map_err(Error::Dsp)?
                                    };
                                    let template = active
                                        .source_gain
                                        .as_ref()
                                        .map_or(old_restore, |s| &s.normal);
                                    let ordinary =
                                        self.sources.quota.ordinary.load(Ordering::Acquire);
                                    self.topology.recovery =
                                        Some(transition::reanchor(template, &actual, ordinary)?);
                                    if let Some(source) = active.source_gain.as_mut() {
                                        source.retarget(&source.normal.clone(), ordinary)?;
                                    }
                                    self.topology.recovery_offset = 0;
                                    if let Some(result) = transition::$source(
                                        &mut active.source_gain,
                                        &active.compiled,
                                        &mut active.state,
                                        raw,
                                        &mut $output[..count],
                                    ) {
                                        result.map_err(Error::Dsp)?;
                                    } else {
                                        active
                                            .state
                                            .$ramp(
                                                &active.compiled,
                                                self.topology.recovery.as_ref().unwrap(),
                                                0,
                                                raw,
                                                &mut $output[..count],
                                            )
                                            .map_err(Error::Dsp)?;
                                    }
                                    self.topology.recovery_offset = n as u32;
                                    self.topology.staged.recovery_frames += n as u32;
                                } else {
                                    next.map_err(Error::Dsp)?;
                                    if phase == TopologyPhase::Guard {
                                        #[cfg(test)]
                                        let _active_probe =
                                            attribution::span(attribution::ACTIVE, n);
                                        if let Some(result) = transition::$source(
                                            &mut active.source_gain,
                                            &active.compiled,
                                            &mut active.state,
                                            raw,
                                            &mut $output[..count],
                                        ) {
                                            result.map_err(Error::Dsp)?;
                                        } else {
                                            active
                                                .state
                                                .$ramp(
                                                    &active.compiled,
                                                    self.topology
                                                        .guard_curve
                                                        .as_ref()
                                                        .ok_or(Error::Invariant)?,
                                                    self.topology.offset,
                                                    raw,
                                                    &mut $output[..count],
                                                )
                                                .map_err(Error::Dsp)?;
                                        }
                                    } else {
                                        #[cfg(test)]
                                        let active_probe =
                                            attribution::span(attribution::ACTIVE, n);
                                        if let Some(result) = transition::$source(
                                            &mut active.source_gain,
                                            &active.compiled,
                                            &mut active.state,
                                            raw,
                                            &mut $old[..count],
                                        ) {
                                            result.map_err(Error::Dsp)?;
                                        } else {
                                            active
                                                .state
                                                .$hold(
                                                    &active.compiled,
                                                    old_guard,
                                                    raw,
                                                    &mut $old[..count],
                                                )
                                                .map_err(Error::Dsp)?;
                                        }
                                        #[cfg(test)]
                                        drop(active_probe);
                                        #[cfg(test)]
                                        let _mix_probe = attribution::span(attribution::MIX, n);
                                        processing::eq::$mix(
                                            mix,
                                            self.topology.offset,
                                            channels,
                                            &$old[..count],
                                            &$new[..count],
                                            &mut $output[..count],
                                        )
                                        .map_err(Error::Dsp)?;
                                    }
                                }
                            }
                        }
                    }
                    #[cfg(test)]
                    let final_probe = attribution::span(attribution::FINAL, n);
                    output_apply!(
                        self.output,
                        $output,
                        count,
                        channels,
                        n,
                        physical_start + done as u64,
                        $ty,
                        $variant
                    );
                    let final_gain = if self.output.command.is_some() {
                        pcm::Gain::new(1.0, false)?
                    } else {
                        gain
                    };
                    let part = pcm::pack_float(
                        pcm::PcmView::new(
                            pcm::Samples::Interleaved(&$output[..count]),
                            n,
                            meta.layout,
                        )?,
                        encoding,
                        pcm::Gain::new(final_gain.scalar() as $ty, final_gain.muted())?,
                        meta.active_channels,
                        dest,
                    )?;
                    #[cfg(test)]
                    drop(final_probe);
                    #[cfg(test)]
                    let _history_probe = attribution::span(attribution::HISTORY, n);
                    for row in raw.chunks_exact(channels) {
                        let start = self.history_cursor * channels;
                        $history[start..start + channels].copy_from_slice(row);
                        self.history_cursor =
                            (self.history_cursor + 1) % ($history.len() / channels);
                        self.history_frames =
                            (self.history_frames + 1).min($history.len() / channels);
                    }
                    self.history_total = self
                        .history_total
                        .checked_add(n as u64)
                        .ok_or(Error::Capacity)?;
                    part
                }};
            }
            let part = match &mut self.scratch {
                Scratch::F32 {
                    input,
                    output,
                    old_output,
                    new_output,
                    history,
                } => process!(
                    input,
                    output,
                    old_output,
                    new_output,
                    history,
                    f32,
                    F32,
                    process_f32,
                    process_gain_ramp_f32,
                    process_gain_target_f32,
                    mix_f32,
                    source_f32
                ),
                Scratch::F64 {
                    input,
                    output,
                    old_output,
                    new_output,
                    history,
                } => process!(
                    input,
                    output,
                    old_output,
                    new_output,
                    history,
                    f64,
                    F64,
                    process_f64,
                    process_gain_ramp_f64,
                    process_gain_target_f64,
                    mix_f64,
                    source_f64
                ),
            };
            if let Some((binding, phase)) = processing {
                self.note_processing(
                    meta,
                    offset + done,
                    physical_start + done as u64,
                    n,
                    phase,
                    binding,
                )?;
            }
            if rejected_first_guard || rejected_priming {
                let rejected = self.second.take().ok_or(Error::Invariant)?;
                self.retire(
                    rejected,
                    contract::DspState::Rejected,
                    contract::DspReason::NumericalFault,
                );
                self.topology.clear();
            } else {
                self.topology.advance(n);
                if phase == TopologyPhase::Fade
                    && self.topology.staged.phase == TopologyPhase::Restore
                {
                    self.source_restore_second()?;
                }
            }
            if self.topology.staged.phase == TopologyPhase::Done && self.second.is_some() {
                let next = self.second.take().ok_or(Error::Invariant)?;
                let old = self.active.replace(next).ok_or(Error::Invariant)?;
                self.retire(
                    old,
                    contract::DspState::Superseded,
                    contract::DspReason::Stale,
                );
                self.adoption = self.adoption.checked_add(1).ok_or(Error::Capacity)?;
                self.applied = false;
                self.ramp_offset = 0;
                self.accepted_ramp_frames = 0;
                self.topology.recovery = None;
                self.topology.recovery_offset = 0;
                self.topology.guard_curve = None;
            }
            stats.samples += part.samples;
            stats.clipped += part.clipped;
            done += n;
        }
        if let Some(start) = new_only_start {
            self.note_applied(
                meta,
                physical_start
                    .checked_add(start as u64)
                    .ok_or(Error::Clock)?,
                frames - start,
            )?;
        }
        self.staged_frames += frames;
        Ok(stats)
    }

    pub(super) fn note_applied(
        &mut self,
        meta: pcm::BlockMeta,
        physical_start: u64,
        frames: usize,
    ) -> Result<()> {
        let span = pcm::FrameSpan {
            start: physical_start,
            frames: frames as u64,
        };
        span.end()?;
        let epoch = std::num::NonZeroU64::new(meta.identity.output_epoch).ok_or(Error::Stale)?;
        let already = self.staged[..self.staged_len]
            .iter()
            .flatten()
            .any(|event| event.adoption == Some(self.adoption));
        if frames > 0 && !self.applied && !already {
            let mut receipt = self
                .active
                .as_ref()
                .ok_or(Error::Invariant)?
                .receipt(contract::DspState::Applied, None);
            receipt.span = Some(contract::AcceptedOutputSpan {
                output_epoch: epoch,
                span,
            });
            receipt.identity = meta.identity;
            self.stage(Staged {
                reply: Reply {
                    receipt,
                    retired: None,
                },
                adoption: Some(self.adoption),
            });
        }
        Ok(())
    }
}
