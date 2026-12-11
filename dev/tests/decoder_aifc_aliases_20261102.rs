// SPDX-License-Identifier: GPL-3.0-only
use super::*;

use super::pcm_fixture::{ALIAS_CASES, ExpectedSamples, alias_case};

fn float_case(bytes: &[u8], expected: &[f64], bits: u16, ch: usize) -> usize {
    let probe = crate::probe(input(bytes), Cancellation::default()).unwrap();
    let mut d = Decoder::open(input(bytes), Cancellation::default(), segment()).unwrap();
    assert_eq!(d.spec(), &probe.stream);
    assert_eq!(d.spec().channels, ch);
    assert_eq!(
        d.spec().native,
        if bits == 32 {
            NativeEncoding::F32
        } else {
            NativeEncoding::F64
        }
    );
    let total = expected.len() / ch;
    assert_eq!(d.spec().declared_frames, Some(total as u64));
    float_suffix(&mut d, expected, 0, Precision::Adaptive);
    let mut legs = 1;
    for target in [0, 1, 17.min(total), total - 1, total] {
        let old = d.segment();
        d.seek(old, target as u64, old.decode_generation + 1)
            .unwrap();
        float_suffix(&mut d, expected, target, Precision::ForceF64);
        legs += 1;
    }
    let old = d.segment();
    d.seek(old, 0, old.decode_generation + 1).unwrap();
    let mut at = 0;
    loop {
        match d
            .with_native(d.segment(), 257, |i| {
                assert_eq!(
                    i.native,
                    if bits == 32 {
                        NativeEncoding::F32
                    } else {
                        NativeEncoding::F64
                    }
                );
                for f in 0..i.chunk.frames {
                    for c in 0..ch {
                        let actual = match &i.samples {
                            NativePcm::F32(p) => f64::from(p[c][f]),
                            NativePcm::F64(p) => p[c][f],
                            _ => panic!(),
                        };
                        assert_eq!(actual.to_bits(), expected[(at + f) * ch + c].to_bits());
                    }
                }
                i.chunk.frames
            })
            .unwrap()
        {
            NativeRead::Chunk { value, .. } => at += value,
            NativeRead::End(e) => {
                assert_eq!(at, total);
                assert_eq!(e.observed_frames, total as u64);
                break;
            }
        }
    }
    assert!(d.native_scratch.is_empty());
    legs + 1
}
#[test]
fn d51_authored_18_alias_witnesses_exact_native_precision_pcm_seek_eof() {
    let mut carriers = 0;
    let mut legs = 0;
    for (tag, bits) in ALIAS_CASES {
        for ch in [1, 2] {
            let (bytes, expected) = alias_case(tag, bits, ch);
            match expected {
                ExpectedSamples::Float(samples) => legs += float_case(&bytes, &samples, bits, ch),
                ExpectedSamples::Integer(samples) => {
                    integer_case(
                        bytes,
                        &samples,
                        bits.div_ceil(8) * 8,
                        bits,
                        ch,
                        tag != b"raw ",
                        std::str::from_utf8(tag).unwrap(),
                    );
                    legs += 8;
                }
            }
            carriers += 1;
        }
    }
    assert_eq!((carriers, legs), (18, 140));
}
#[test]
fn d51_twos_precision_padding_raw_unsigned_and_named_endian_float_aliases() {
    let mut integers_count = 0;
    let mut float_count = 0;
    let mut float_legs = 0;
    for n in [37, 2501] {
        for ch in [1, 2] {
            for bits in 1u16..=32 {
                let stored = bits.div_ceil(8) * 8;
                let expected = integers(bits, n, ch);
                for padding in [false, true] {
                    if padding && bits == stored {
                        continue;
                    }
                    let bytes = aiff(
                        &integer_bytes(&expected, stored, bits, false, false, padding),
                        bits,
                        ch as u16,
                        n as u32,
                        Some(b"twos"),
                    );
                    integer_case(
                        bytes,
                        &expected,
                        stored,
                        bits,
                        ch,
                        true,
                        "twos signed high-aligned precision",
                    );
                    integers_count += 1;
                }
            }
            for (tag, bits, little, unsigned) in [
                (*b"raw ", 8, false, true),
                (*b"in24", 24, false, false),
                (*b"in32", 32, false, false),
            ] {
                let expected = integers(bits, n, ch);
                let bytes = aiff(
                    &integer_bytes(&expected, bits, bits, little, unsigned, false),
                    bits,
                    ch as u16,
                    n as u32,
                    Some(&tag),
                );
                integer_case(
                    bytes,
                    &expected,
                    bits,
                    bits,
                    ch,
                    !unsigned,
                    "named exact stored scalar/endian",
                );
                integers_count += 1;
            }
            for (tag, bits) in [(*b"fl32", 32), (*b"fl64", 64)] {
                let expected = (0..n * ch).map(|i| ieee(bits, i)).collect::<Vec<_>>();
                let bytes = aiff(
                    &float_bytes(&expected, bits, false),
                    bits,
                    ch as u16,
                    n as u32,
                    Some(&tag),
                );
                float_legs += float_case(&bytes, &expected, bits, ch);
                float_count += 1;
            }
        }
    }
    assert_eq!((integers_count, float_count, float_legs), (252, 8, 56));
    println!(
        "D51_AUTHORED integer_carriers={integers_count} native_direct_F64_legs={} existing_float_alias_carriers={float_count} float_native_suffix_IEEE_legs={float_legs} full_twos_valid1through32_and_padding_tolerance_once=true",
        integers_count * 8
    );
}
#[test]
fn d51_empty_aliases_finish_seek_zero_and_do_not_invoke_consumers() {
    let mut cases = 0;
    for ch in [1u16, 2] {
        for (tag, bits) in [
            (*b"raw ", 8),
            (*b"twos", 8),
            (*b"twos", 16),
            (*b"twos", 24),
            (*b"twos", 32),
            (*b"in24", 24),
            (*b"in32", 32),
            (*b"fl32", 32),
            (*b"fl64", 64),
        ] {
            let bytes = aiff(&[], bits, ch, 0, Some(&tag));
            let mut d = Decoder::open(input(&bytes), Cancellation::default(), segment()).unwrap();
            let mut out = [17.0; 2];
            let old = d.segment();
            let mut calls = 0;
            assert!(matches!(
                d.read_precision(
                    old,
                    Precision::ForceF64,
                    Output::F64(&mut out[..ch as usize])
                )
                .unwrap(),
                Read::End(End {
                    observed_frames: 0,
                    ..
                })
            ));
            assert_eq!(out, [17.0; 2]);
            assert!(matches!(
                d.with_native(old, 1, |_| {
                    calls += 1;
                })
                .unwrap(),
                NativeRead::End(_)
            ));
            assert_eq!(calls, 0);
            d.seek(old, 0, old.decode_generation + 1).unwrap();
            assert_eq!(d.position(), 0);
            cases += 1;
        }
    }
    assert_eq!(cases, 18);
    println!("D51_EMPTY exact_zero_frame_aliases={cases} actual_EOF_seek0_no_consumer=true");
}
#[test]
fn d51_alias_width_names_physical_extents_and_changed_scalar_stay_checked() {
    let mut cases = 0;
    for (tag, bits) in [
        (*b"raw ", 7),
        (*b"raw ", 16),
        (*b"in24", 20),
        (*b"in24", 32),
        (*b"in32", 24),
        (*b"23ni", 32),
        (*b"FL32", 32),
        (*b"FL64", 64),
        (*b"Fl32", 32),
        (*b"RAW ", 8),
        (*b"in20", 20),
        (*b"23NI", 32),
    ] {
        let bytes = aiff(&[0; 16], bits, 1, 2, Some(&tag));
        assert!(matches!(
            crate::probe(input(&bytes), Cancellation::default()),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(
            Decoder::open(input(&bytes), Cancellation::default(), segment()),
            Err(Error::Unsupported(_))
        ));
        cases += 1;
    }
    for (tag, bits) in ALIAS_CASES {
        for ch in [1, 2] {
            let (original, _) = alias_case(tag, bits, ch);
            for fix_form in [false, true] {
                let mut bad = original[..original.len() - 1].to_vec();
                if fix_form {
                    let len = bad.len() as u32 - 8;
                    bad[4..8].copy_from_slice(&len.to_be_bytes());
                }
                assert!(matches!(
                    crate::probe(input(&bad), Cancellation::default()),
                    Err(Error::Invalid(_))
                ));
                cases += 1;
            }
        }
    }
    for (tag, bits, unsigned, little) in [(*b"raw ", 8, true, false), (*b"sowt", 32, false, true)] {
        let original = integers(bits, 37, 2);
        let good = aiff(
            &integer_bytes(&original, bits, bits, little, unsigned, false),
            bits,
            2,
            37,
            Some(&tag),
        );
        for mode in 1..=4 {
            let trace = Arc::new(Trace::default());
            let mut d = Decoder::open(
                Box::new(Memory {
                    bytes: Arc::new(good.clone()),
                    trace: trace.clone(),
                }),
                Cancellation::default(),
                segment(),
            )
            .unwrap();
            let mut first = [0i32; 2];
            assert!(matches!(
                d.read(d.segment(), Output::I32(&mut first)).unwrap(),
                Read::Chunk(_)
            ));
            let old = d.segment();
            let cursor = d.position();
            if mode == 4 {
                let mut changed = good.clone();
                let at = changed.windows(4).position(|v| v == b"COMM").unwrap() + 8 + 18;
                changed[at..at + 4].copy_from_slice(if unsigned { b"twos" } else { b"in32" });
                *trace.alternate.lock().unwrap() = Some(changed);
            } else {
                trace.mode.store(mode, Ordering::SeqCst);
            }
            let error = d.seek(old, 17, old.decode_generation + 1).unwrap_err();
            assert!(match mode {
                1 | 3 => matches!(error,Error::Io(e) if e.raw_os_error()==Some(5)),
                2 => matches!(error, Error::Canceled),
                _ => matches!(error, Error::ConfigurationChanged),
            });
            assert_eq!((d.position(), d.segment()), (cursor, old));
            let reads = trace.reads.lock().unwrap().len();
            let mut out = [19.0; 4];
            assert!(matches!(
                d.read_precision(old, Precision::ForceF64, Output::F64(&mut out)),
                Err(Error::Failed)
            ));
            assert_eq!(out, [19.0; 4]);
            assert!(matches!(
                d.seek(old, 0, old.decode_generation + 1),
                Err(Error::Failed)
            ));
            assert_eq!(trace.reads.lock().unwrap().len(), reads);
            drop(d);
            assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
            cases += 1;
        }
    }
    assert_eq!(cases, 56);
    println!(
        "D51_NEGATIVE controls={cases} exact_width_names_extent_pad_source_IO_cancel_IOwins_and_equal_size_signedness_endian_mutation=true sticky_unchanged_cursor_generation_destination_original_retire=true"
    );
}
