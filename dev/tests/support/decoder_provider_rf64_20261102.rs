//! GPL-3.0-only. Actual ordinary-provider RF64 occurrence-table join, CC0 PCM.
use super::*;

fn rf64(wave: &[u8], frames: usize, root_sentinel: bool, data_sentinel: bool) -> Vec<u8> {
    let fmt_bytes = u32::from_le_bytes(wave[16..20].try_into().unwrap()) as usize;
    let data_at = 20 + fmt_bytes + fmt_bytes % 2;
    assert_eq!(&wave[data_at..data_at + 4], b"data");
    let data_bytes = u32::from_le_bytes(wave[data_at + 4..data_at + 8].try_into().unwrap());
    let mut body = wave[12..].to_vec();
    if data_sentinel {
        body[data_at - 12 + 4..data_at - 12 + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    let mut out = b"RF64\0\0\0\0WAVEds64".to_vec();
    out.extend(76u32.to_le_bytes()); // 28 control bytes plus four12-byte records.
    out.extend(0u64.to_le_bytes());
    out.extend(u64::from(data_bytes).to_le_bytes());
    out.extend((frames as u64).to_le_bytes());
    out.extend(4u32.to_le_bytes());
    for (id, n) in [
        (*b"JUNK", 3u64),
        (*b"PAD ", 5),
        (*b"JUNK", 7),
        (*b"UNUS", 123),
    ] {
        out.extend(id);
        out.extend(n.to_le_bytes());
    }
    // The ordinary JUNK occurrence consumes no table entry. Repeated JUNK
    // sentinels therefore bind3then7 despite the interleaved PAD and unused row.
    for (id, n, sentinel) in [
        (*b"JUNK", 3u32, true),
        (*b"JUNK", 4, false),
        (*b"PAD ", 5, true),
        (*b"JUNK", 7, true),
    ] {
        out.extend(id);
        out.extend(if sentinel { u32::MAX } else { n }.to_le_bytes());
        out.extend((0..n).map(|i| (i * 17 + 9) as u8));
        if n % 2 != 0 {
            out.push(0);
        }
    }
    out.extend(body);
    let riff_size = out.len() as u64 - 8;
    out[20..28].copy_from_slice(&riff_size.to_le_bytes());
    out[4..8].copy_from_slice(
        &(if root_sentinel {
            u32::MAX
        } else {
            riff_size as u32
        })
        .to_le_bytes(),
    );
    out
}

#[test]
fn provider_rf64_occurrence_tables_preserve_native_subbyte_roles_seek_and_actual_eof() {
    let fixture = Fixture::new();
    let mut configurations = 0;
    let mut legs = 0;
    for root_sentinel in [false, true] {
        for data_sentinel in [false, true] {
            for valid in [1u16, 3, 7, 16, 20, 24, 32] {
                for mask in [4u32, 3, 0x3ffff] {
                    for frames in [0usize, 2053] {
                        let (wave, oracle) =
                            carrier(valid, mask, mask, true, 0, mask == 0x3ffff, frames);
                        let bytes = rf64(&wave, frames, root_sentinel, data_sentinel);
                        configurations += 1;
                        let mut targets = vec![0, 73, frames.saturating_sub(1), frames];
                        targets.retain(|v| *v <= frames);
                        targets.sort_unstable();
                        targets.dedup();
                        for precision in [
                            pcm::PrecisionPolicy::Adaptive,
                            pcm::PrecisionPolicy::ForceF64,
                        ] {
                            for &anchor in &targets {
                                let name = format!("rf64-{configurations}-{legs}.wav");
                                let mut provider = bridge::DecoderProvider::new(Authority(
                                    Arc::new(AtomicBool::new(true)),
                                ));
                                let inspected =
                                    bridge::inspect(fixture.put(&name, &bytes), Default::default())
                                        .unwrap();
                                assert_eq!(
                                    inspected.availability(),
                                    bridge::Availability::Symphonia
                                );
                                let spec = inspected.spec().unwrap();
                                assert_eq!(spec.layout.mask(), mask);
                                assert_eq!(
                                    spec.native,
                                    pcm::NativeSample::Integer(
                                        pcm::IntegerSpec::new(
                                            (valid.div_ceil(8) * 8) as u8,
                                            valid as u8,
                                            valid > 8,
                                            pcm::Alignment::Left,
                                        )
                                        .unwrap()
                                    )
                                );
                                let decision = policy::shared_decision(
                                    policy::EndpointKey {
                                        id: "synthetic-rf64-no-endpoint".into(),
                                        generation: 9,
                                    },
                                    policy::Source {
                                        rate: spec.rate,
                                        layout: spec.layout,
                                        native: spec.native,
                                    },
                                    policy::Preferences {
                                        precision,
                                        ..Default::default()
                                    },
                                    policy::Tuple::new(
                                        spec.rate,
                                        mask,
                                        pcm::Encoding::Float64,
                                        policy::HeaderForm::Extensible,
                                    )
                                    .unwrap()
                                    .wire(),
                                )
                                .unwrap();
                                let segment =
                                    provider.register(inspected, stamp(), decision).unwrap();
                                let (cancel, _) = cancellation(&segment);
                                let mut source = provider.open(&segment, cancel).unwrap();
                                assert!(
                                    std::fs::OpenOptions::new()
                                        .write(true)
                                        .open(fixture.0.join(&name))
                                        .is_err()
                                );
                                source.seek(fence(&segment), anchor as u64).unwrap();
                                let mut sink = Sink {
                                    identity: segment.identity,
                                    next: anchor as u64,
                                    channels: mask.count_ones() as usize,
                                    mask,
                                    native: spec.native,
                                    oracle: &oracle,
                                    calls: 0,
                                };
                                loop {
                                    match source.consume(fence(&segment), &mut sink).unwrap() {
                                        ReadStatus::Chunk => (),
                                        ReadStatus::VerifiedEnd { source_end } => {
                                            assert_eq!(source_end, frames as u64);
                                            break;
                                        }
                                    }
                                }
                                assert_eq!(sink.next, frames as u64);
                                assert_eq!(sink.calls == 0, anchor == frames);
                                source.retire().unwrap();
                                drop(source);
                                provider.unregister(segment.identity).unwrap();
                                legs += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(configurations, 168);
    assert_eq!(legs, 840);
    println!(
        "RF64_ORDINARY_PROVIDER configurations={configurations} exact_precision_seek_EOF_legs={legs} original_readonly_cleanup=true no_endpoint=true"
    );
}
