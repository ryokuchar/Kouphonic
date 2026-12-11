// GPL-3.0-only. Only missing integer geometry and maximum source overlap cases.
use super::*;

fn row(rate: u32, precision: pcm::Precision, frames: usize) -> Row {
    Row {
        base: Config {
            rate,
            mask: 3,
            precision,
            frames,
            slow: false,
            integer: true,
            encoding: pcm::Encoding::Float32,
        },
        bits: Some(if precision == pcm::Precision::F32 {
            24
        } else {
            32
        }),
    }
}
fn compile_cached(
    compiler: &mut DspCompiler,
    row: Row,
    key: &DspKey,
    kind: u8,
    gain: f64,
) -> Result<CompiledDsp> {
    compiler
        .compile(
            CompileRequest {
                profile: ProfileDspSpec {
                    enabled: kind != 3,
                    bands: &shape(kind, row.base.precision),
                    suppress_boosts: kind != 0,
                },
                gain: GainInput {
                    requested_db: gain,
                    peak: PeakInput::Unknown,
                },
                rate: row.base.rate,
                precision: row.base.precision,
                matrix: matrix(row.base),
                basis: InputBasis {
                    source: key.identity.segment,
                    header_policy: 0,
                    matrix: 1,
                    src: 1,
                },
                horizon: native_rounding::compiled_horizon(),
            },
            || false,
        )
        .map_err(Error::Dsp)
}
pub(super) fn cached_bank(
    g: &mut Graph,
    row: Row,
    revision: u64,
    kind: u8,
) -> Result<Box<Prepared>> {
    let key = key_for(row, 1, revision);
    let compiled = compile_cached(&mut g.compiler, row, &key, kind, 0.0)?;
    let readiness = ready(&key, &compiled, vec![key.clone()]);
    Prepared::new(key, compiled, readiness)
}
pub(super) fn source_packet(row: Row, g: &mut Graph) -> Result<Box<SourceExchangePacket>> {
    let basis = source_runtime_basis(&mut g.renderer, &mut g.port);
    let mut compiled: [Option<CompiledDsp>; 3] = [const { None }; 3];
    let mut entries = [const { None }; 3];
    for i in 0..3 {
        let anchor = g.views[i].as_ref().unwrap();
        let mut key = anchor.key().clone();
        let b = key_for(row, 2, key.dsp_revision.get());
        key.identity = b.identity;
        key.source = b.source;
        key.metadata_revision = b.metadata_revision;
        let gain = [-3.0, -6.0, -9.0][i];
        let numerical = compile_cached(&mut g.compiler, row, &key, i as u8, gain)?;
        let readiness = ready(&key, &numerical, vec![anchor.key().clone()]);
        let selection = GainSelection {
            requested_mode: ReplayGainMode::Disabled,
            availability: GainAvailability::Disabled,
            target: TargetLoudness::default(),
            selected: None,
            preamp_branch: PreampBranch::WithoutGain,
            preamp_db: PreampDb::new(gain).unwrap(),
            requested_db: gain,
            diagnostics: BoundedVec::new(vec![]).unwrap(),
        };
        entries[i] = Some(SourceProfileEntry::prepare(
            anchor, key, selection, readiness, &numerical,
        )?);
        compiled[i] = Some(numerical);
    }
    let mut pairs = [const { None }; 3];
    for (slot, (a, b)) in [(0, 1), (0, 2), (1, 2)].into_iter().enumerate() {
        pairs[slot] = Some(SourcePairEntry::prepare(
            entries[a].as_ref().unwrap(),
            compiled[a].as_ref().unwrap(),
            entries[b].as_ref().unwrap(),
            compiled[b].as_ref().unwrap(),
        )?);
    }
    SourceExchangePacket::prepare(
        g.port.reserve_source_exchange()?,
        SourceExchangeRequest {
            token: OperationToken::new(101).unwrap(),
            job: CompileJobId::new(1).unwrap(),
            serial: SourceBindingSerial::new(1).unwrap(),
        },
        basis,
        entries,
        pairs,
    )
}
pub(super) fn source_overlap(row: Row, trial: usize) -> Value {
    let c = row.base;
    let mut g = match Graph::new_enforcing_live_policy(c) {
        Ok(g) => g,
        Err(e) => {
            return json!({"row":format!("{row:?}"),"trial":trial,"error":format!("setup:{e:?}")});
        }
    };
    normalize_slots(&mut g, row.bits);
    let mut samples = Samples {
        rows: Vec::with_capacity(2048),
        over: 0,
        content: 0,
    };
    let mut markers = Vec::new();
    let result = (|| -> Result<()> {
        let old = cached_bank(&mut g, row, 1, 0)?;
        let setup = initial_setup(&old, row);
        let identity = old.key.identity;
        assert!(!g.renderer.prepare_initial_dsp(&setup, identity)?);
        g.submit(old, 0)?;
        assert!(g.renderer.prepare_initial_dsp(&setup, identity)?);
        drop(setup);
        samples.service(&mut g, 1, "overlap_initial")?;
        for _ in 0..(c.rate as usize * 32 / 1000).div_ceil(c.frames) + 8 {
            samples.service(&mut g, 1, "overlap_history")?;
        }
        let next = cached_bank(&mut g, row, 2, 1)?;
        g.submit(next, 1)?;
        let mut audible = false;
        for _ in 0..2048 {
            let receipts = samples.service(&mut g, 1, "overlap_before_B")?;
            if receipts.iter().any(|r| r.state == ReceiptState::Rejected) {
                return Err(Error::HandoffNotReady);
            }
            let f = g.renderer.dsp().unwrap();
            if f.topology_progress().0.phase == TopologyPhase::Fade && f.topology.offset > 0 {
                assert_eq!(f.active.as_ref().unwrap().key.dsp_revision.get(), 1);
                assert_eq!(f.second.as_ref().unwrap().key.dsp_revision.get(), 2);
                audible = true;
                break;
            }
        }
        if !audible {
            return Err(Error::HandoffNotReady);
        }
        let latest = cached_bank(&mut g, row, 3, 2)?;
        g.submit(latest, 2)?;
        assert_eq!(g.port.preparation_owners(), 3);
        if native_rounding::guard_requested() {
            g.output_command(2, 0.25)?;
        }
        assert_eq!(g.compiler.stats().builds, 96);
        let packet = source_packet(row, &mut g)?;
        assert_eq!(g.compiler.stats().entries, 96);
        assert_eq!(
            g.compiler.stats().builds,
            96,
            "B must share existing certificates"
        );
        g.port
            .submit_source_exchange(packet)
            .map_err(|_| Error::Busy)?;
        let before = g.at;
        // One old-source tail frame and B's remaining frames share one native
        // write. The temporary publication coordinate is control-only.
        g.publish(1, 1);
        g.at += 1;
        g.publish(2, c.frames - 1);
        g.at = before;
        let slots = 1 + (c.frames - 1).div_ceil(c.frames.min(256));
        let receipts =
            samples.service_prepared(&mut g, "source_B_three_owner_first_write", slots)?;
        if native_rounding::guard_requested() {
            g.output_command(3, 0.75)?;
        }
        assert_eq!(g.at - before, c.frames as u64);
        if receipts.iter().any(|r| r.state == ReceiptState::Rejected) {
            return Err(Error::HandoffNotReady);
        }
        let mut committed = false;
        while let Some(reply) = g.port.take_source_exchange_reply() {
            match reply.kind() {
                SourceReplyKind::Committed { span, owners, .. } => {
                    assert_eq!(span.span.start, before + 1);
                    assert_eq!(span.span.frames, (c.frames - 1) as u64);
                    assert_eq!(owners.iter().flatten().count(), 3);
                    committed = true;
                }
                SourceReplyKind::Rejected(_) => return Err(Error::HandoffNotReady),
                _ => {}
            }
            drop(reply);
        }
        if !committed {
            return Err(Error::HandoffNotReady);
        }
        markers.push(
            json!({"source_B_native_committed":true,"profile_owners_before_first_B":3,
            "source_anchors":3,"source_pairs":3,"B_first_output_frame":before}),
        );
        let mut latest_applied = receipts
            .iter()
            .any(|r| r.revision.get() == 3 && r.state == ReceiptState::Applied);
        for _ in 0..2048 {
            let receipts = samples.service(&mut g, 2, "source_B_three_owner_transition")?;
            if receipts.iter().any(|r| r.state == ReceiptState::Rejected) {
                return Err(Error::HandoffNotReady);
            }
            latest_applied |= receipts
                .iter()
                .any(|r| r.revision.get() == 3 && r.state == ReceiptState::Applied);
            if latest_applied
                && g.renderer.dsp().unwrap().topology_progress().0.phase == TopologyPhase::Done
            {
                break;
            }
        }
        if !latest_applied {
            return Err(Error::HandoffNotReady);
        }
        keep_active_view(&mut g);
        for _ in 0..32 {
            samples.service(&mut g, 2, "source_B_three_owner_steady")?;
        }
        if native_rounding::guard_requested() {
            samples.service(&mut g, 2, "native_tail_excitation")?;
            for _ in 0..8 {
                samples.service(&mut g, 2, "native_retained_zero_tail")?;
            }
        }
        Ok(())
    })();
    json!({"cohort_kind":"source_overlap","row":format!("{row:?}"),"trial":trial,"rate":c.rate,"mask":c.mask,
        "precision":format!("{:?}",c.precision),"integer_valid_bits":row.bits,"output_encoding":format!("{:?}",c.encoding),
        "service_frames":c.frames,"reserved_buffer_frames":g.renderer.limits.buffer_frames,
        "budget_ns":c.frames as f64*1e9/c.rate as f64,"samples":samples.rows,"overshoots":samples.over,
        "markers":markers,"error":result.err().map(|e|format!("{e:?}")),"content_frames":samples.content,
        "native_accepted_frames":g.output.frames,"silence_frames":g.renderer.submissions().silence,
        "cache_entries":g.compiler.stats().entries,"certificate_builds":g.compiler.stats().builds})
}

#[test]
fn integer_boundary_source_fixture_smoke() {
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        let value = source_overlap(row(48000, precision, 32), 0);
        assert!(value["error"].is_null(), "{value}");
    }
    let value = cohort(row(48000, pcm::Precision::F64, 1024), 0);
    assert!(value["error"].is_null(), "{value}");
    let _normal = NormalFloatInput::enter();
    let mut floating = row(48000, pcm::Precision::F64, 64);
    floating.base.integer = false;
    floating.bits = None;
    let value = cohort(floating, 0);
    assert!(value["error"].is_null(), "{value}");
}

#[test]
#[ignore = "Only missing finite integer boundaries and three-owner source overlap"]
fn resource_integer_boundaries_and_source_overlap() {
    assert!(!cfg!(debug_assertions));
    let mut rows = Vec::new();
    for rate in [44100, 48000] {
        for precision in [pcm::Precision::F32, pcm::Precision::F64] {
            for frames in [32, 256, 1024] {
                for trial in 0..3 {
                    let mut value = cohort(row(rate, precision, frames), trial);
                    value["cohort_kind"] = json!("integer_boundary");
                    rows.push(value);
                }
            }
            for frames in [32, 1024] {
                for trial in 0..3 {
                    rows.push(source_overlap(row(rate, precision, frames), trial));
                }
            }
        }
    }
    // Only the previously refused float-stress routes at64 frames. The
    // ordinary finite fixture is zero or2^-24<=abs(x)<=1; never a PCM clamp.
    for rate in [44100, 48000] {
        for precision in [pcm::Precision::F32, pcm::Precision::F64] {
            for trial in 0..3 {
                let _normal = NormalFloatInput::enter();
                let mut floating = row(rate, precision, 64);
                floating.base.integer = false;
                floating.bits = None;
                let mut value = cohort(floating, trial);
                value["cohort_kind"] = json!("normal_float");
                value["input_domain"] =
                    json!("zero or finite2^-24<=abs(x)<=1; fixture domain, no production clamp");
                rows.push(value);
            }
        }
    }
    assert_eq!(rows.len(), 72);
    println!(
        "R_RESOURCE_JSON:{}",
        json!({"schema":6,"scope":"Only missing integer quanta and actual three-owner B overlap; reuse prior24 passing runs; gate closed","rows":rows})
    );
}
