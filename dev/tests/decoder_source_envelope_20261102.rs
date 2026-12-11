// SPDX-License-Identifier: GPL-3.0-only
use super::source_envelope::*;
fn verified(h: &[u8], length: u64) -> Result<Id3Envelope, Error> {
    match parse_header(h, length)? {
        Acquisition::Verified(envelope) => Ok(envelope),
        Acquisition::FooterRequired(_) => panic!("test expected header-only envelope"),
    }
}
fn header(version: u8, flags: u8, body: u32) -> [u8; 10] {
    let mut h = [b'I', b'D', b'3', version, 0, flags, 0, 0, 0, 0];
    for i in 0..4 {
        h[9 - i] = ((body >> (i * 7)) & 127) as u8;
    }
    h
}
const ADTS: [u8; 7] = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x7f, 0xfc];
#[test]
fn borrowed_id3_short_magic_profile_error_classes_and_extents() {
    for n in 0..10 {
        assert_eq!(
            verified(&[0; 10][..n], 100),
            Err(Error::ShortHeader {
                required: 10,
                actual: n
            })
        );
    }
    assert_eq!(verified(&[0; 10], 100), Err(Error::BadMagic));
    for version in [0, 1, 5, 255] {
        assert_eq!(
            verified(&header(version, 0, 0), 10),
            Err(Error::UnsupportedVersion(version))
        );
    }
    for version in [2, 3, 4] {
        for size in [0, 1, 262144, 262145, 16777216, 268435455] {
            let h = header(version, 0, size);
            let total = u64::from(size) + 10;
            let parsed = verified(&h, total + 7).unwrap();
            assert_eq!(parsed.original_header(), h);
            assert_eq!(parsed.body_bytes(), size);
            assert_eq!(parsed.audio_start(), total);
            assert_eq!(verified(&h, total - 1), Err(Error::PhysicalExtent));
            let mut bad = h;
            bad[4] = 255;
            assert_eq!(
                verified(&bad, total + 7).unwrap_err().class(),
                Class::Unsupported
            );
            for i in 6..10 {
                let mut bad = h;
                bad[i] |= 128;
                assert_eq!(
                    verified(&bad, total + 7),
                    Err(Error::UnsupportedSynchsafeSize)
                );
                assert_eq!(
                    verified(&bad, total + 7).unwrap_err().class(),
                    Class::Unsupported
                );
            }
        }
    }
    assert!(matches!(
        parse_header(&header(4, 0x10, 0), 20),
        Ok(Acquisition::FooterRequired(_))
    ));
    for version in [2, 3, 4] {
        assert_eq!(
            verified(&header(version, 1, 0), 10),
            Err(Error::ReservedFlags)
        );
    }
}
#[test]
fn raw_and_id3_observation_dispositions_never_require_ten_raw_bytes() {
    for len in 0..7 {
        assert_eq!(
            Observation::raw(&ADTS[..len], len as u64),
            Err(Error::ShortHeader {
                required: 7,
                actual: len
            })
        );
    }
    for len in [7, 8, 9, 10, 1000] {
        let observation = Observation::raw(&ADTS, len).unwrap();
        let mut capture = Capture::new(observation);
        assert_eq!(capture.state(), State::RawIncomplete { header_coverage: 0 });
        capture.observe(0, &ADTS).unwrap();
        assert_eq!(capture.finish(), Ok(observation));
        assert_eq!(observation.view().audio_start(), 0);
        assert_eq!(observation.view().logical_length(), len);
    }
    let h = header(3, 0, 1000);
    let env = verified(&h, 1024).unwrap();
    let observation = Observation::id3(env, &ADTS).unwrap();
    let mut c = Capture::new(observation);
    c.observe(0, &h).unwrap();
    assert_eq!(
        c.state(),
        State::Id3Incomplete {
            envelope_coverage: 0x3ff,
            adts_coverage: 0
        }
    );
    c.observe(1010, &ADTS).unwrap();
    assert_eq!(c.finish(), Ok(observation));
    assert_eq!(observation.view().physical_range(0, 7), Ok(1010));
    assert_ne!(Observation::raw(&ADTS, 1024).unwrap(), observation);
}
#[test]
fn split_reversed_coverage_conflicts_and_incomplete_publication_stay_sticky() {
    let mut cases = 0;
    for body in [0, 1, 262145, 268435455] {
        for version in [2, 3, 4] {
            let h = header(version, 0, body);
            let origin = u64::from(body) + 10;
            let env = verified(&h, origin + 7).unwrap();
            let expected = Observation::id3(env, &ADTS).unwrap();
            for reverse in [false, true] {
                let mut c = Capture::new(expected);
                let mut bytes = (0..10)
                    .map(|i| (i as u64, h[i]))
                    .chain((0..7).map(|i| (origin + i as u64, ADTS[i])))
                    .collect::<Vec<_>>();
                if reverse {
                    bytes.reverse();
                }
                for &(at, byte) in &bytes {
                    c.observe(at, &[byte]).unwrap();
                }
                assert_eq!(c.finish(), Ok(expected));
                for &(at, byte) in &bytes {
                    let mut conflict = c;
                    let error = Error::ConflictingRead {
                        physical_offset: at,
                    };
                    assert_eq!(conflict.observe(at, &[byte ^ 1]), Err(error));
                    assert_eq!(conflict.observe(at, &[byte]), Err(error));
                    assert_eq!(conflict.finish(), Err(error));
                }
                cases += 1;
            }
            for missing in 0..17 {
                let mut c = Capture::new(expected);
                for i in 0..17 {
                    if i != missing {
                        let (at, byte) = if i < 10 {
                            (i as u64, h[i])
                        } else {
                            (origin + (i - 10) as u64, ADTS[i - 10])
                        };
                        c.observe(at, &[byte]).unwrap();
                    }
                }
                let error = c.finish().unwrap_err();
                assert!(matches!(error, Error::IncompleteObservation { .. }));
                assert_eq!(error.class(), Class::SourceChanged);
                assert_eq!(c.observe(0, &h), Err(error));
            }
        }
    }
    assert_eq!(cases, 24);
}
#[test]
fn logical_ranges_original_eof_overflow_and_opaque_body_capture_are_bounded() {
    for body in [0, 1, 262145, 268435455] {
        let h = header(4, 0, body);
        let start = u64::from(body) + 10;
        let env = verified(&h, start + 19).unwrap();
        let view = env.view();
        for logical in 0..=19 {
            for count in 0..=20 {
                let result = view.physical_range(logical, count);
                assert_eq!(
                    result,
                    if logical + count as u64 <= 19 {
                        Ok(start + logical)
                    } else {
                        Err(Error::PhysicalExtent)
                    }
                );
            }
        }
        assert_eq!(view.physical_range(u64::MAX, 1), Err(Error::PhysicalExtent));
        assert_eq!(view.physical_range(19, 0), Ok(start + 19));
        let expected = Observation::id3(env, &ADTS).unwrap();
        let mut capture = Capture::new(expected);
        if body > 0 {
            capture.observe(10, &[0xad]).unwrap();
            assert_eq!(
                capture.state(),
                State::Id3Incomplete {
                    envelope_coverage: 0,
                    adts_coverage: 0
                }
            );
        }
        assert_eq!(capture.observe(u64::MAX, &[0]), Err(Error::PhysicalExtent));
        assert_eq!(capture.observe(0, &h), Err(Error::PhysicalExtent));
    }
    println!(
        "D12_LEAF capture_bytes={} observation_bytes={} no_heap=true native_wiring=false",
        std::mem::size_of::<Capture>(),
        std::mem::size_of::<Observation>()
    );
}
