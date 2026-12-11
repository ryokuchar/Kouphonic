// GPL-3.0-only. Exact normal factory geometry; synthetic PCM and fake native writes.
use super::*;

// Preserve complete producer slots across 480-frame services. Published and
// rendered positions differ; never truncate queued A to manufacture a B edge.
fn publish(g: &mut Graph, published: &mut u64, source: u64, frames: usize, stage: &str) {
    let rendered = g.at;
    begin(stage, *published, g.config.rate);
    g.at = *published;
    g.publish(source, frames);
    g.at = rendered;
    *published += frames as u64;
}
fn ensure(g: &mut Graph, published: &mut u64, source: u64, frames: usize, stage: &str) {
    while *published - g.at < frames as u64 {
        publish(g, published, source, g.writer.limits.slot_frames, stage);
    }
    assert!(*published - g.at <= (frames + g.writer.limits.slot_frames) as u64);
}
fn service(
    g: &mut Graph,
    samples: &mut Samples,
    frames: usize,
    stage: &str,
) -> Result<Vec<Receipt>> {
    let before = g.renderer.dsp().unwrap().topology_progress().0;
    begin(stage, g.at, g.config.rate);
    let started = Instant::now();
    let filled = crate::playback::pcm::assert_no_heap(|| {
        g.renderer.service(&mut g.output, frames, unity())
    })?;
    let ns = started.elapsed().as_nanos() as u64;
    assert_eq!(filled, frames, "No starvation, silence or invented frames");
    g.at += frames as u64;
    samples.content += frames as u64;
    assert_eq!(g.renderer.submissions().content, samples.content);
    assert_eq!(g.renderer.submissions().silence, 0);
    assert_eq!(g.output.frames, samples.content);
    let mut receipts = Vec::new();
    while let Some(reply) = g.port.take_reply() {
        receipts.push(reply.receipt);
        drop(reply);
    }
    while g.port.take_output_reply().is_some() {}
    assert!(g.port.take_output_cost_refusal().is_none());
    assert!(receipts.iter().all(|r| r.state != ReceiptState::Rejected));
    let after = g.renderer.dsp().unwrap().topology_progress().0;
    let period_over = ns > 10_000_000;
    samples.over += usize::from(period_over);
    samples.rows.push(
        json!({"stage":stage,"phase_entry":format!("{:?}",before.phase),
        "phase_exit":format!("{:?}",after.phase),"revision":before.revision.map(|r|r.get()),
        "ns":ns,"frames":frames,"period_overshoot":period_over,
        "receipts":receipts.iter().map(|r|format!("{r:?}")).collect::<Vec<_>>()}),
    );
    Ok(receipts)
}
fn run(precision: pcm::Precision, slot: usize) -> Value {
    let _scope = Scope::enter();
    let mut observation = OBSERVATION.get();
    observation.geometry = true;
    observation.horizon = 2400;
    observation.slot_frames = slot;
    OBSERVATION.set(observation);
    let row = row(precision, 2400);
    let mut g = Graph::new_enforcing_live_policy(row.base).unwrap();
    assert_eq!(g.writer.limits.slot_frames, slot);
    assert_eq!(g.renderer.limits.buffer_frames, 2400);
    let mut samples = Samples {
        rows: Vec::with_capacity(256),
        over: 0,
        content: 0,
    };
    let mut published = 0;
    let mut markers = Vec::new();
    let result = (|| -> Result<()> {
        let old = integer_boundaries::cached_bank(&mut g, row, 1, 0)?;
        let setup = initial_setup(&old, row);
        let identity = old.key.identity;
        assert!(!g.renderer.prepare_initial_dsp(&setup, identity)?);
        g.submit(old, 0)?;
        assert!(g.renderer.prepare_initial_dsp(&setup, identity)?);
        assert!(g.port.ordinary_scalar_guard_active());
        // Native Session's Ready threshold is five serial slots, or ceil(B/S)
        // otherwise. Retain that much content before logical initial prefill.
        let ready_slots = if slot == 1200 {
            5
        } else {
            2400usize.div_ceil(slot)
        };
        for _ in 0..ready_slots {
            publish(&mut g, &mut published, 1, slot, "normal_initial_prefill");
        }
        service(&mut g, &mut samples, 2400, "normal_initial_prefill")?;
        for _ in 0..10 {
            ensure(&mut g, &mut published, 1, 2400, "normal_history");
            service(&mut g, &mut samples, 2400, "normal_history")?;
        }
        let next = integer_boundaries::cached_bank(&mut g, row, 2, 1)?;
        g.submit(next, 1)?;
        let mut audible = false;
        // A full 2400-frame call can skip the entire 960-frame Fade in a
        // single observation. Use the actual 480-frame refill to place B.
        for _ in 0..128 {
            ensure(&mut g, &mut published, 1, 480, "normal_period_positioning");
            service(&mut g, &mut samples, 480, "normal_period_positioning")?;
            let f = g.renderer.dsp().unwrap();
            if f.topology_progress().0.phase == TopologyPhase::Fade && f.topology.offset > 0 {
                assert_eq!(f.active.as_ref().unwrap().key.dsp_revision.get(), 1);
                assert_eq!(f.second.as_ref().unwrap().key.dsp_revision.get(), 2);
                audible = true;
                break;
            }
        }
        assert!(audible, "Place B during an actual audible two-bank fade");
        let latest = integer_boundaries::cached_bank(&mut g, row, 3, 2)?;
        g.submit(latest, 2)?;
        assert_eq!(g.port.preparation_owners(), 3);
        g.output_command(2, 0.25)?;
        let packet = integer_boundaries::source_packet(row, &mut g)?;
        assert_eq!(g.compiler.stats().entries, 96);
        assert_eq!(g.compiler.stats().builds, 96);
        g.port
            .submit_source_exchange(packet)
            .map_err(|_| Error::Busy)?;
        if published == g.at {
            // A final one-frame EOF tail is valid; existing queued A is kept.
            publish(&mut g, &mut published, 1, 1, "normal_source_tail");
        }
        let old_tail = published - g.at;
        assert!(old_tail > 0 && old_tail < 2400);
        ensure(&mut g, &mut published, 2, 2400, "normal_three_owner_B");
        let before = g.at;
        let receipts = service(&mut g, &mut samples, 2400, "normal_three_owner_B")?;
        let mut committed = false;
        while let Some(reply) = g.port.take_source_exchange_reply() {
            match reply.kind() {
                SourceReplyKind::Committed {
                    span,
                    owners,
                    serial,
                } => {
                    assert_eq!(serial.get(), 1);
                    assert_eq!(span.span.start, before + old_tail);
                    assert_eq!(span.span.frames, 2400 - old_tail);
                    assert_eq!(owners.iter().flatten().count(), 3);
                    committed = true;
                }
                SourceReplyKind::Rejected(_) => return Err(Error::HandoffNotReady),
                _ => {}
            }
            drop(reply);
        }
        assert!(committed);
        markers.push(json!({"source_B_native_committed":true,"owners":3,"anchors":3,"pairs":3,
            "A_tail_frames":old_tail,"B_first_frame":before+old_tail,"B_first_frames":2400-old_tail}));
        g.output_command(3, 0.75)?;
        let mut latest_applied = receipts
            .iter()
            .any(|r| r.revision.get() == 3 && r.state == ReceiptState::Applied);
        for _ in 0..128 {
            ensure(&mut g, &mut published, 2, 2400, "normal_B_transition");
            let receipts = service(&mut g, &mut samples, 2400, "normal_B_transition")?;
            latest_applied |= receipts
                .iter()
                .any(|r| r.revision.get() == 3 && r.state == ReceiptState::Applied);
            if latest_applied
                && g.renderer.dsp().unwrap().topology_progress().0.phase == TopologyPhase::Done
            {
                break;
            }
        }
        assert!(latest_applied);
        assert_eq!(
            g.renderer.dsp().unwrap().topology_progress().0.phase,
            TopologyPhase::Done
        );
        keep_active_view(&mut g);
        for _ in 0..16 {
            ensure(&mut g, &mut published, 2, 480, "normal_B_period_steady");
            service(&mut g, &mut samples, 480, "normal_B_period_steady")?;
        }
        for _ in 0..16 {
            ensure(&mut g, &mut published, 2, 2400, "normal_B_full_steady");
            service(&mut g, &mut samples, 2400, "normal_B_full_steady")?;
        }
        // Flush existing tiny slots before normal excitation, then empty that
        // producer slot boundary before publishing retained-tail zeros.
        let pending = (published - g.at) as usize;
        if pending > 0 {
            service(&mut g, &mut samples, pending, "normal_tiny_flush")?;
        }
        publish(&mut g, &mut published, 2, 2400, "native_tail_excitation");
        service(&mut g, &mut samples, 2400, "native_tail_excitation")?;
        assert_eq!(published, g.at);
        for _ in 0..8 {
            ensure(&mut g, &mut published, 2, 2400, "native_retained_zero_tail");
            service(&mut g, &mut samples, 2400, "native_retained_zero_tail")?;
        }
        assert_eq!(g.port.preparation_owners(), 1);
        Ok(())
    })();
    let o = OBSERVATION.get();
    json!({"rate":48000,"mask":3,"precision":format!("{precision:?}"),"output_encoding":"Float32",
        "wake_period_frames":480,"wake_budget_ns":10000000,"reserved_buffer_frames":2400,
        "pcm_slot_frames":slot,"pcm_slots":8,"compiled_horizon":2400,"arithmetic_window":256,
        "samples":samples.rows,"period_overshoots":samples.over,"markers":markers,
        "error":result.err().map(|e|format!("{e:?}")),"content_frames":samples.content,
        "native_accepted_frames":g.output.frames,"silence_frames":g.renderer.submissions().silence,
        "normal_slots":o.normal_slots,"tiny_slots":o.tiny_slots,"zero_slots":o.zero_slots,
        "writes":o.writes,"zero_tail_nonzero_samples":o.zero_tail_nonzero_samples,
        "cache_entries":g.compiler.stats().entries,"certificate_builds":g.compiler.stats().builds,
        "transport_prepared_bytes":g.renderer.limits.prepared_bytes})
}
#[test]
#[ignore = "Only actual normal480/2400 geometry, both widths and native Session slot rules"]
fn resource_native_geometry_480_2400() {
    assert!(!cfg!(debug_assertions));
    assert_eq!(processing::eq::NUMERICAL_POLICY, 3);
    let mut rows = Vec::new();
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        for slot in [1200, 512] {
            let value = run(precision, slot);
            assert!(value["error"].is_null(), "{value}");
            assert_eq!(value["native_accepted_frames"], value["content_frames"]);
            assert_eq!(value["silence_frames"], 0);
            assert!(value["zero_tail_nonzero_samples"].as_u64().unwrap() > 0);
            rows.push(value);
        }
    }
    println!(
        "R_RESOURCE_JSON:{}",
        json!({"schema":9,"scope":"Exact normal factory480/2400; real slot rules; component only, no hardware or scheduling admission","rows":rows})
    );
}
