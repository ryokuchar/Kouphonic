// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn expectation(body: u32, revision: u8) -> (Observation, Vec<(u64, u8)>) {
    let mut h = [b'I', b'D', b'3', 4, revision, 0x10, 0, 0, 0, 0];
    for i in 0..4 {
        h[9 - i] = ((body >> (i * 7)) & 127) as u8;
    }
    let Acquisition::FooterRequired(pending) = parse_header(&h, u64::from(body) + 27).unwrap()
    else {
        panic!()
    };
    let mut footer = h;
    footer[..3].copy_from_slice(b"3DI");
    let envelope = verify_footer(pending, &footer).unwrap();
    let adts = [0xff, 0xf1, 0x50, 0x80, 1, 0x7f, 0xfc];
    let observation = Observation::id3(envelope, &adts).unwrap();
    let bytes = h
        .into_iter()
        .enumerate()
        .map(|(i, b)| (i as u64, b))
        .chain(
            footer
                .into_iter()
                .enumerate()
                .map(|(i, b)| (pending.footer_offset() + i as u64, b)),
        )
        .chain(
            adts.into_iter()
                .enumerate()
                .map(|(i, b)| (envelope.audio_start() + i as u64, b)),
        )
        .collect();
    (observation, bytes)
}

#[test]
fn d39_footer_capture_requires_all_27_original_bytes_and_retains_new_conflicts() {
    let mut completed = 0;
    let mut conflicts = 0;
    let mut omissions = 0;
    for body in [0, 15, 65550, 268435455] {
        for revision in [0, 1, 254] {
            let (expected, bytes) = expectation(body, revision);
            for reverse in [false, true] {
                let mut c = Capture::new(expected);
                let mut ordered = bytes.clone();
                if reverse {
                    ordered.reverse();
                }
                for &(at, b) in &ordered {
                    c.observe(at, &[b]).unwrap();
                }
                assert_eq!(c.finish(), Ok(expected));
                completed += 1;
                for &(at, b) in &bytes {
                    let mut conflict = c;
                    let error = Error::ConflictingRead {
                        physical_offset: at,
                    };
                    assert_eq!(conflict.observe(at, &[b ^ 1]), Err(error));
                    assert_eq!(conflict.observe(at, &[b]), Err(error));
                    assert_eq!(conflict.finish(), Err(error));
                    conflicts += 1;
                }
                for missing in 0..27 {
                    let mut c = Capture::new(expected);
                    for (i, &(at, b)) in ordered.iter().enumerate() {
                        if i != missing {
                            c.observe(at, &[b]).unwrap();
                        }
                    }
                    let err = c.finish().unwrap_err();
                    assert!(matches!(
                        err,
                        Error::IncompleteObservation {
                            required: 0x7ffffff,
                            ..
                        }
                    ));
                    assert_eq!(err.class(), Class::SourceChanged);
                    assert_eq!(
                        c.observe(ordered[missing].0, &[ordered[missing].1]),
                        Err(err)
                    );
                    omissions += 1;
                }
            }
        }
    }
    println!(
        "D39_CAPTURE complete={completed} new_conflicts={conflicts} omissions={omissions} before_callback_success_required=true"
    );
}

#[test]
fn d39_footer_capture_separates_envelope_from_audio_and_measures_enclosing_types() {
    let (observation, bytes) = expectation(65550, 254);
    let mut c = Capture::new(observation);
    for &(at, b) in &bytes[..20] {
        c.observe(at, &[b]).unwrap();
    }
    assert_eq!(
        c.state(),
        State::Id3Incomplete {
            envelope_coverage: 0xfffff,
            adts_coverage: 0
        }
    );
    for &(at, b) in &bytes[20..] {
        c.observe(at, &[b]).unwrap();
    }
    assert_eq!(c.finish(), Ok(observation));
    let mut c = Capture::new(observation);
    c.observe(10, &[0xa5; 17]).unwrap();
    assert_eq!(
        c.state(),
        State::Id3Incomplete {
            envelope_coverage: 0,
            adts_coverage: 0
        }
    );
    assert_eq!(std::mem::size_of::<Id3Envelope>(), 48);
    assert_eq!(std::mem::size_of::<PendingFooter>(), 32);
    assert_eq!(std::mem::size_of::<Acquisition>(), 56);
    assert_eq!(std::mem::size_of::<Observation>(), 56);
    assert_eq!(std::mem::size_of::<Capture>(), 88);
    println!(
        "D39_LAYOUT envelope=48 pending=32 acquisition=56 observation=56 capture=88 state={} no_heap_in_capture=true",
        std::mem::size_of::<State>()
    );
}
