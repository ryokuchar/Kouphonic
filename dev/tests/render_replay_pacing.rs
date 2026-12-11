// GPL-3.0-only. Deterministic pacing, prefix chronology and cancellation controls.
use super::*;
use crate::playback::typed_transport::dsp::topology_pack::{attribution, ratio_allowance};

const REPLAY_MASK: u32 = pcm::Conventional::QuadBack.mask();
const CHANNELS: usize = REPLAY_MASK.count_ones() as usize;

fn config() -> Config {
    Config {
        rate: 384000,
        mask: REPLAY_MASK,
        precision: pcm::Precision::F32,
        frames: 256,
        slow: false,
        integer: false,
        encoding: pcm::Encoding::Float64,
    }
}
fn sample(frame: u64, ch: usize) -> f32 {
    (frame % 97) as f32 * 0.00001 + ch as f32 * 0.000001
}
fn patterned(g: &mut Graph, n: usize) {
    let _unqualified_probe = g.unqualified_probe.then(live_probe::Scope::enter);
    g.publish(1, n);
    let mut slot = g.renderer.ready.pop().unwrap();
    let Data::F32(values) = &mut slot.data else {
        panic!("f32 fixture")
    };
    for frame in 0..n {
        for ch in 0..CHANNELS {
            values[frame * CHANNELS + ch] = sample(g.at + frame as u64, ch);
        }
    }
    assert!(g.writer.ready.push(slot).is_ok());
    crate::playback::pcm::assert_no_heap(|| g.renderer.service(&mut g.output, n, unity())).unwrap();
    g.at += n as u64;
}
fn graph(chunk: usize) -> Graph {
    // Exercise fractional pacing while keeping the renderer within its memory cap.
    attribution::set_replay_ratio(Some((4, 3)));
    let mut g = Graph::new(config()).unwrap();
    let old = prepared_resource(&mut g.compiler, config(), 1).unwrap();
    g.submit(old, 0).unwrap();
    while g.at < 4096 {
        let n = chunk.min((4096 - g.at) as usize);
        patterned(&mut g, n);
        g.drain();
    }
    let next = prepared_resource(&mut g.compiler, config(), 2).unwrap();
    g.submit(next, 1).unwrap();
    g
}
fn prefix_oracle(g: &Graph) {
    let f = g.renderer.dsp().unwrap();
    let bank = f.second.as_ref().unwrap();
    let transition::Shape::TwoBank { new_guard, .. } = &bank.transition.as_ref().unwrap().shape
    else {
        panic!("two banks")
    };
    let mut oracle = processing::eq::DspState::new(&bank.compiled);
    let end = f.topology.replay_next;
    let mut at = 0u64;
    let mut raw = [0f32; 256 * CHANNELS];
    let mut output = [0f32; 256 * CHANNELS];
    while at < end {
        let n = (end - at).min(256) as usize;
        for frame in 0..n {
            for ch in 0..CHANNELS {
                raw[frame * CHANNELS + ch] = sample(at + frame as u64, ch);
            }
        }
        oracle
            .process_gain_target_f32(
                &bank.compiled,
                new_guard,
                &raw[..n * CHANNELS],
                &mut output[..n * CHANNELS],
            )
            .unwrap();
        at += n as u64;
    }
    for frame in 0..64 {
        for ch in 0..CHANNELS {
            raw[frame * CHANNELS + ch] = sample(end + frame as u64, ch);
        }
    }
    let expected = oracle
        .check_gain_target_f32(&bank.compiled, new_guard, &raw[..64 * CHANNELS])
        .unwrap();
    let actual = bank
        .state
        .check_gain_target_f32(&bank.compiled, new_guard, &raw[..64 * CHANNELS])
        .unwrap();
    assert_eq!(actual.first_filter_input, expected.first_filter_input);
    assert_eq!(actual.section_output, expected.section_output);
    assert_eq!(actual.section_accumulator, expected.section_accumulator);
    assert_eq!(actual.final_output, expected.final_output);
}

#[test]
fn replay_pacing_control_fractional_split_quota_and_overflow() {
    for start in [0, 1, 2, 4095, u64::MAX - 2048] {
        let pieces = [1, 7, 63, 64, 65, 128, 256];
        let mut at = start;
        let mut sum = 0;
        for n in pieces {
            let q = ratio_allowance(at, n, 4, 3).unwrap();
            assert!(q >= n && q <= 2 * n);
            sum += q;
            at += n as u64;
        }
        assert_eq!(
            sum,
            ratio_allowance(start, (at - start) as usize, 4, 3).unwrap()
        );
    }
    assert_eq!(ratio_allowance(u64::MAX, 1, 4, 3), Err(Error::Capacity));
    assert_eq!(ratio_allowance(0, 256, 1, 1), Err(Error::Capacity));
}

#[test]
fn replay_pacing_control_progress_prefix_chronology_and_split_periods() {
    for chunk in [63, 64, 128, 256] {
        let mut g = graph(chunk);
        let command = g.at;
        let mut prefix_seen = false;
        let mut guard_at = None;
        for _ in 0..2048 {
            let before = g.renderer.dsp().unwrap().topology_progress().1;
            let history = g.renderer.dsp().unwrap().history_total;
            let start = g.at;
            patterned(&mut g, chunk);
            let f = g.renderer.dsp().unwrap();
            let after = f.topology_progress().1;
            if before.phase == TopologyPhase::Priming || before.phase == TopologyPhase::Idle {
                let work = (after.replayed_frames - before.replayed_frames)
                    + (after.guard_frames - before.guard_frames);
                assert!(work as usize <= ratio_allowance(start, chunk, 4, 3).unwrap());
            }
            if after.phase == TopologyPhase::Priming {
                let (num, den) = f.priming_ratio().unwrap();
                assert_eq!(u128::from(num) * 3, u128::from(den) * 4);
                assert!(f.history_total - f.topology.replay_next <= 4096);
                if !prefix_seen && f.topology.replay_next > history {
                    prefix_oracle(&g);
                    prefix_seen = true;
                }
            }
            if after.guard_frames > 0 && guard_at.is_none() {
                guard_at = Some(g.at - command);
            }
            assert_eq!(g.renderer.submissions().content, g.at);
            assert_eq!(g.renderer.submissions().silence, 0);
            g.drain();
            if after.phase == TopologyPhase::Done {
                break;
            }
        }
        assert!(
            prefix_seen,
            "chronological current prefix exercised at{chunk}"
        );
        assert!(guard_at.unwrap() <= 384000 * 40 / 1000 + chunk as u64);
        assert_eq!(
            g.renderer.dsp().unwrap().topology_progress().1.phase,
            TopologyPhase::Done
        );
    }
}

#[test]
fn replay_pacing_control_latest_cancels_prefix_and_native_cancel_has_no_progress() {
    let mut g = graph(256);
    let mut prefix = false;
    for _ in 0..128 {
        let history = g.renderer.dsp().unwrap().history_total;
        patterned(&mut g, 256);
        g.drain();
        let f = g.renderer.dsp().unwrap();
        if f.topology_progress().1.phase == TopologyPhase::Priming
            && f.topology.replay_next > history
        {
            prefix = true;
            break;
        }
    }
    assert!(prefix);
    let old_address =
        &**g.renderer.dsp().unwrap().second.as_ref().unwrap() as *const Prepared as usize;
    let latest = prepared_resource(&mut g.compiler, config(), 3).unwrap();
    g.submit(latest, 2).unwrap();
    patterned(&mut g, 256);
    let mut actual_return = false;
    while let Some(reply) = g.port.take_reply() {
        if reply.receipt.revision == DspRevision::new(2).unwrap() {
            assert_eq!(reply.receipt.state, contract::DspState::Superseded);
            assert_eq!(
                &**reply.retired.as_ref().unwrap() as *const Prepared as usize,
                old_address
            );
            actual_return = true;
        }
    }
    assert!(actual_return);
    assert_eq!(
        g.renderer.dsp().unwrap().topology_progress().1.revision,
        Some(DspRevision::new(3).unwrap())
    );
    let accepted = g.renderer.dsp().unwrap().topology_progress().1;
    let content = g.renderer.submissions().content;
    g.renderer.control.request(2).unwrap();
    assert_eq!(
        g.renderer.service(&mut g.output, 256, unity()),
        Err(Error::Canceled)
    );
    assert_eq!(g.renderer.dsp().unwrap().topology_progress().1, accepted);
    assert_eq!(g.renderer.submissions().content, content);
    assert!(
        !replies(&mut g.port)
            .iter()
            .any(|r| r.revision == DspRevision::new(3).unwrap()
                && r.state == contract::DspState::Applied)
    );
    g.renderer.quiesce(&mut g.output).unwrap();
    assert_eq!(g.renderer.control.acknowledged(), 2);
}
