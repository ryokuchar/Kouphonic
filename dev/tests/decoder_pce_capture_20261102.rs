//! GPL-3.0-only. Isolated original-PCE capture contract, no native/runtime permit.
#![cfg(windows)]
#[allow(dead_code)]
#[path = "../../src/decoder_provider/adts_framing.rs"]
mod adts_framing;
#[path = "../../src/decoder_provider/adts_pce_capture.rs"]
mod capture;
use capture::{Capture, Class, Error, Expected};
use kouphonic_decoder_core::source_envelope as envelope;

fn original() -> Vec<u8> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let matrix = std::fs::read_to_string(root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r73-adts-profiles/MAX_PCE_CASES.tsv")).unwrap();
    std::fs::read(root.join(matrix.lines().next().unwrap().split('\t').nth(1).unwrap())).unwrap()
}
fn expected(bytes: &[u8], prefix: usize) -> Expected {
    let origin = if prefix == 0 {
        envelope::Observation::raw(&bytes[..7], bytes.len() as u64).unwrap()
    } else {
        let envelope::Acquisition::FooterRequired(pending) =
            envelope::parse_header(&bytes[..10], bytes.len() as u64).unwrap()
        else {
            panic!("Verified footer required");
        };
        let tag = envelope::verify_footer(pending, &bytes[10..20]).unwrap();
        assert_eq!(tag.audio_start(), prefix as u64);
        envelope::Observation::id3(tag, &bytes[prefix..prefix + 7]).unwrap()
    };
    // Only the pure private candidate grammar is selected in this isolated
    // test target. No native DLL or production module/gate is invoked.
    adts_framing::with_pce_candidate_for_test(|| {
        let header = adts_framing::header(bytes[prefix..prefix + 7].try_into().unwrap()).unwrap();
        let adts_framing::PceRead::Complete(pce) =
            adts_framing::pce_prefix(header, &bytes[prefix + 7..]).unwrap()
        else {
            panic!("Original full prefix incomplete");
        };
        Expected::new(origin, pce).unwrap()
    })
}

#[test]
fn pce_capture_raw_and_verified_footer_use_original_offsets_and_zero_seeded_coverage() {
    let raw = original();
    let mut tagged = b"ID3\x04\0\x10\0\0\0\0".to_vec();
    tagged.extend_from_slice(b"3DI\x04\0\x10\0\0\0\0");
    tagged.extend_from_slice(&raw);
    for (bytes, prefix) in [(&raw[..], 0), (&tagged[..], 20)] {
        let e = expected(bytes, prefix);
        let mut c = Capture::new(e);
        assert_eq!(c.covered(), 0);
        assert!(!c.complete());
        assert_eq!(e.physical_start(), prefix as u64 + 7);
        assert_eq!(e.original_length(), bytes.len() as u64);
        let n = e.pce().encoded().len();
        assert!(n <= 263 && n > 255);
        c.observe(0, &bytes[..prefix + 7]).unwrap();
        assert_eq!(c.covered(), 0);
        for index in (0..n).rev() {
            let at = prefix + 7 + index;
            c.observe(at as u64, &bytes[at..at + 1]).unwrap();
        }
        assert!(c.complete());
        assert_eq!(c.finish().unwrap(), e);
        c.observe(0, bytes).unwrap();
        assert_eq!(c.finish().unwrap(), e);
    }
}

#[test]
fn pce_capture_every_missing_original_byte_fails_sticky_without_completion() {
    let bytes = original();
    let e = expected(&bytes, 0);
    let n = e.pce().encoded().len();
    for missing in 0..n {
        let mut c = Capture::new(e);
        for index in 0..n {
            if index != missing {
                c.observe(7 + index as u64, &bytes[7 + index..8 + index])
                    .unwrap();
            }
        }
        assert_eq!(c.covered() as usize, n - 1);
        let error = c.finish().unwrap_err();
        assert_eq!(
            error,
            Error::Incomplete {
                covered: (n - 1) as u16,
                required: n as u16
            }
        );
        assert_eq!(error.class(), Class::SourceChanged);
        assert_eq!(c.observe(0, &bytes), Err(error));
        assert_eq!(c.finish(), Err(error));
    }
    println!("PCE_CAPTURE missing_original_byte_refusals={n} original_coverage_never_seeded=true");
}

#[test]
fn pce_capture_new_and_repeated_conflicts_preserve_first_cause_and_whole_span_coverage() {
    let bytes = original();
    let e = expected(&bytes, 0);
    let n = e.pce().encoded().len();
    for repeated in [false, true] {
        for index in 0..n {
            let mut c = Capture::new(e);
            if repeated {
                c.observe(0, &bytes).unwrap();
                assert!(c.complete());
            }
            let mut changed = bytes[7..7 + n].to_vec();
            changed[index] ^= 1;
            let error = c.observe(7, &changed).unwrap_err();
            assert_eq!(
                error,
                Error::ConflictingRead {
                    physical_offset: 7 + index as u64
                }
            );
            assert_eq!(error.class(), Class::SourceChanged);
            assert_eq!(c.covered() as usize, if repeated { n } else { 0 });
            assert!(!c.complete());
            assert_eq!(c.observe(0, &bytes), Err(error));
            assert_eq!(c.finish(), Err(error));
        }
    }
    println!(
        "PCE_CAPTURE new_and_repeated_exact_byte_conflicts={} no_callback_span_partial_commit=true",
        n * 2
    );
}

#[test]
fn pce_capture_out_of_extent_and_actual_layouts_have_explicit_units() {
    let bytes = original();
    let e = expected(&bytes, 0);
    for (at, span) in [(u64::MAX, &[0u8][..]), (bytes.len() as u64, &[0u8][..])] {
        let mut c = Capture::new(e);
        assert_eq!(c.observe(at, span), Err(Error::PhysicalExtent));
        assert_eq!(c.covered(), 0);
        assert_eq!(c.finish(), Err(Error::PhysicalExtent));
    }
    println!(
        "PCE_CAPTURE_LAYOUT parsed_Pce={} expected_with_original_range={} option_expected={} capture_with_bitmap_and_fault={} option_capture={} error={} fixed_bitmap=40 no_heap_or_native_claim=true",
        size_of::<adts_framing::Pce>(),
        size_of::<Expected>(),
        size_of::<Option<Expected>>(),
        size_of::<Capture>(),
        size_of::<Option<Capture>>(),
        size_of::<Error>()
    );
}

#[test]
fn pce_capture_theoretical_263_byte_boundary_covers_last_bitmap_bit() {
    // Capture-only descriptor bound: all optional mix bits plus255comment
    // bytes. This is not an encoded-audio/native/reference acceptance carrier.
    let mut bits = Vec::new();
    let mut write = |value: u32, width: usize| {
        for shift in (0..width).rev() {
            bits.push(((value >> shift) & 1) as u8);
        }
    };
    for (value, width) in [
        (5, 3),
        (0, 4),
        (1, 2),
        (3, 4),
        (1, 4),
        (0, 4),
        (0, 4),
        (0, 2),
        (0, 3),
        (0, 4),
        (1, 1),
        (0, 4),
        (1, 1),
        (0, 4),
        (1, 1),
        (0, 3),
        (1, 1),
        (0, 4),
    ] {
        write(value, width);
    }
    while !bits.len().is_multiple_of(8) {
        bits.push(0);
    }
    let mut descriptor = bits
        .chunks_exact(8)
        .map(|byte| byte.iter().fold(0u8, |v, bit| (v << 1) | bit))
        .collect::<Vec<_>>();
    descriptor.push(255);
    descriptor.extend([0xaa; 255]);
    assert_eq!(descriptor.len(), 263);
    let mut bytes = original()[..7].to_vec();
    let length = 7 + descriptor.len() + 1;
    bytes[3] = (bytes[3] & 0xfc) | ((length >> 11) as u8 & 3);
    bytes[4] = (length >> 3) as u8;
    bytes[5] = (bytes[5] & 0x1f) | ((length as u8 & 7) << 5);
    bytes.extend(descriptor);
    bytes.push(0xe0);
    let e = expected(&bytes, 0);
    assert_eq!(e.pce().encoded().len(), 263);
    let mut c = Capture::new(e);
    c.observe(7, &bytes[7..269]).unwrap();
    assert_eq!(c.covered(), 262);
    assert!(!c.complete());
    c.observe(269, &bytes[269..270]).unwrap();
    assert_eq!(c.covered(), 263);
    assert!(c.complete());
    assert_eq!(c.finish().unwrap(), e);
}

#[test]
fn pce_capture_reconstruction_preserves_descriptor_but_requires_new_original_reads() {
    let bytes = original();
    let e = expected(&bytes, 0);
    let mut c = Capture::new(e);
    c.observe(0, &bytes).unwrap();
    assert_eq!(c.finish().unwrap(), e);
    c.begin_reconstruction().unwrap();
    assert_eq!(c.covered(), 0);
    assert!(!c.complete());
    c.observe(0, &bytes).unwrap();
    assert_eq!(c.finish().unwrap(), e);
    c.begin_reconstruction().unwrap();
    let original = c.finish().unwrap_err();
    assert_eq!(original.class(), Class::SourceChanged);
    assert_eq!(c.begin_reconstruction(), Err(original));
    assert_eq!(c.observe(0, &bytes), Err(original));
}
