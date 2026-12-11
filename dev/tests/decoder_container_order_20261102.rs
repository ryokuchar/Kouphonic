// SPDX-License-Identifier: GPL-3.0-only
use super::*;
fn ssnd_first(bytes: &[u8]) -> Vec<u8> {
    let mut chunks = Vec::new();
    let mut at = 12;
    while at < bytes.len() {
        let len = be32(&bytes[at + 4..]) as usize;
        chunks.push(bytes[at..at + 8 + len + (len & 1)].to_vec());
        at += 8 + len + (len & 1);
    }
    chunks.sort_by_key(|c| {
        if &c[..4] == b"FVER" {
            0
        } else if &c[..4] == b"SSND" {
            1
        } else {
            2
        }
    });
    let mut out = bytes[..12].to_vec();
    for c in chunks {
        out.extend(c);
    }
    out
}
#[test]
fn d15_comm_after_ssnd_all_admitted_storage_profiles_exact_pcm_and_seek_descriptor() {
    let mut cases = 0;
    for index in 0..6 {
        for ch in [1, 2] {
            for frames in [37, 4099] {
                let (plain, original) = profile(index, ch, frames);
                let (padded, _, _) = rewrite(&plain, 513, 17, 512);
                for canonical in [plain, padded] {
                    let bytes = ssnd_first(&canonical);
                    let trace = Arc::new(Trace::default());
                    let source = || {
                        Box::new(Memory {
                            bytes: Arc::new(bytes.clone()),
                            trace: trace.clone(),
                        }) as Box<dyn AdmittedSource>
                    };
                    let probe = crate::probe(source(), Cancellation::default()).unwrap();
                    let mut d =
                        Decoder::open(source(), Cancellation::default(), segment()).unwrap();
                    assert_eq!(d.spec(), &probe.stream);
                    assert_eq!(d.spec().declared_frames, Some(frames as u64));
                    float_suffix(&mut d, &original, 0, Precision::ForceF64);
                    for target in [0, 1, frames - 1, frames] {
                        let old = d.segment();
                        d.seek(old, target as u64, old.decode_generation + 1)
                            .unwrap();
                        float_suffix(&mut d, &original, target, Precision::ForceF64);
                    }
                    let old = d.segment();
                    d.seek(old, 0, old.decode_generation + 1).unwrap();
                    borrow_suffix(&mut d, &original);
                    // Equal length/spec and unchanged PCM cannot replace the committed
                    // physical descriptor during original-owner seek reconstruction.
                    *trace.alternate.lock().unwrap() = Some(canonical);
                    let before = d.position();
                    let old = d.segment();
                    assert!(d.seek(old, 0, old.decode_generation + 1).is_err());
                    assert_eq!(d.position(), before);
                    assert_eq!(d.segment(), old);
                    let reads = trace.reads.lock().unwrap().len();
                    assert!(matches!(
                        d.seek(old, 0, old.decode_generation + 1),
                        Err(Error::Failed)
                    ));
                    assert_eq!(trace.reads.lock().unwrap().len(), reads);
                    drop(d);
                    assert_eq!(trace.drops.load(Ordering::SeqCst), 2);
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 48);
    println!(
        "D15_AIFF cases={cases} exact_math_full_suffix_native_EOF=true seek_descriptor_mutations=48"
    );
}
fn fact(bytes: &[u8], count: u32, tail: &[u8]) -> Vec<u8> {
    let mut out = bytes[..12].to_vec();
    let mut body = count.to_le_bytes().to_vec();
    body.extend(tail);
    out.extend(chunk(b"fact", &body, true));
    out.extend_from_slice(&bytes[12..]);
    let size = out.len() as u32 - 8;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}
#[test]
fn d15_wav_opaque_fact_future_fields_exact_float_pcm_seek_eof_and_bounds() {
    let mut cases = 0;
    let mut malformed = 0;
    for ch in [1, 2] {
        for frames in [37, 4099] {
            let original = (0..frames * ch).map(|n| ieee(32, n)).collect::<Vec<_>>();
            let plain = wave(
                &float_bytes(&original, 32, true),
                32,
                32,
                ch as u16,
                true,
                false,
            );
            for tail in [0, 1, 4, 333, 262145] {
                let bytes = fact(&plain, frames as u32, &vec![0xad; tail]);
                let trace = Arc::new(Trace::default());
                let mut d = Decoder::open(
                    Box::new(Memory {
                        bytes: Arc::new(bytes.clone()),
                        trace: trace.clone(),
                    }),
                    Cancellation::default(),
                    segment(),
                )
                .unwrap();
                float_suffix(&mut d, &original, 0, Precision::ForceF64);
                for target in [0, 1, frames - 1, frames] {
                    let old = d.segment();
                    d.seek(old, target as u64, old.decode_generation + 1)
                        .unwrap();
                    float_suffix(&mut d, &original, target, Precision::ForceF64);
                }
                // Only the fact DWORD is read; opaque tail size does not allocate
                // or charge body bytes against actual header-read work.
                for &(at, n) in trace.reads.lock().unwrap().iter() {
                    assert!(
                        at + n as u64 <= 24 || at >= 24 + tail as u64,
                        "fact tail read {at}+{n}"
                    );
                }
                drop(d);
                cases += 1;
                for mode in 0..7 {
                    let mut bad = bytes.clone();
                    match mode {
                        0..=3 => bad[16..20].copy_from_slice(&(mode as u32).to_le_bytes()),
                        4 => bad[16..20].copy_from_slice(&u32::MAX.to_le_bytes()),
                        5 => {
                            bad.pop();
                        }
                        6 => {
                            let duplicate = bad[12..20 + 4 + tail + (tail & 1)].to_vec();
                            bad.extend(duplicate);
                            let size = bad.len() as u32 - 8;
                            bad[4..8].copy_from_slice(&size.to_le_bytes());
                        }
                        _ => unreachable!(),
                    }
                    assert!(
                        Decoder::open(input(&bad), Cancellation::default(), segment()).is_err()
                    );
                    malformed += 1;
                }
            }
        }
    }
    assert_eq!((cases, malformed), (20, 140));
    println!(
        "D15_FACT positives={cases} malformed={malformed} maximum_opaque_tail=262145 no_body_reads=true"
    );
}
