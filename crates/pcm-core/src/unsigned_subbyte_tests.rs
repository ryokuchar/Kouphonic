use super::*;
use crate::{Conventional, Encoding, Gain, IntegerPack, PrecisionPolicy, Samples, pack_integer};

#[test]
fn p_unsigned_subbyte_exhaustive_alignment_midpoint_padding_and_inverse() {
    for valid in 1..=8u8 {
        for alignment in [Alignment::Left, Alignment::Right] {
            let spec = IntegerSpec::new(8, valid, false, alignment).unwrap();
            assert_eq!(spec.container_bits(), 8);
            assert_eq!(spec.valid_bits(), valid);
            assert!(!spec.signed());
            for raw in 0..=255u32 {
                let code = match alignment {
                    Alignment::Left => raw / (1u32 << (8 - valid)),
                    Alignment::Right => raw % (1u32 << valid),
                };
                let centered = i64::from(code) - (1i64 << (valid - 1));
                let expected = (centered * (1i64 << (32 - valid))) as i32;
                assert_eq!(spec.normalize(raw), expected);
                assert_eq!(spec.normalize(raw | 0xabcd_ff00), expected);
                assert_eq!(
                    (i64::from(expected) / (1i64 << (32 - valid))) + (1i64 << (valid - 1)),
                    i64::from(code)
                );
                if valid == 8 {
                    assert_eq!(expected, ((raw as i32) - 128) << 24);
                }
                assert_eq!(
                    PrecisionPolicy::Adaptive.select(NativeSample::Integer(spec), false),
                    Precision::F32
                );
                assert_eq!(
                    PrecisionPolicy::ForceF64.select(NativeSample::Integer(spec), false),
                    Precision::F64
                );
            }
        }
    }
    for valid in [0, 9] {
        assert!(IntegerSpec::new(8, valid, false, Alignment::Left).is_err());
    }
    for container in [0, 7, 16, 24, 32] {
        assert!(IntegerSpec::new(container, 1, false, Alignment::Right).is_err());
    }
    for container in [8, 16, 24, 32] {
        for valid in 1..=container {
            let modulus = 1u64 << valid;
            for code in [0, modulus / 2 - 1, modulus / 2, modulus - 1] {
                for alignment in [Alignment::Left, Alignment::Right] {
                    let raw = (code
                        << if alignment == Alignment::Left {
                            container - valid
                        } else {
                            0
                        }) as u32;
                    let signed = if code >= modulus / 2 {
                        code as i64 - modulus as i64
                    } else {
                        code as i64
                    };
                    let expected = (signed * (1i64 << (32 - valid))) as i32;
                    assert_eq!(
                        IntegerSpec::new(container, valid, true, alignment)
                            .unwrap()
                            .normalize(raw),
                        expected
                    );
                }
            }
        }
    }
}

#[test]
fn p_unsigned_subbyte_normalized_pack_exact_gain_mute_and_no_added_noise() {
    let layout = Conventional::Mono.layout();
    for valid in 1..=8u8 {
        for alignment in [Alignment::Left, Alignment::Right] {
            let spec = IntegerSpec::new(8, valid, false, alignment).unwrap();
            let input: Vec<_> = (0..=255).map(|raw| spec.normalize(raw)).collect();
            for scalar in [1.0, 0.5] {
                for bypass in [false, true] {
                    let plan = IntegerPack {
                        valid_bits: valid,
                        policy: PrecisionPolicy::Adaptive,
                        encoding: Encoding::Pcm16,
                        active_channels: 1,
                        allow_bypass: bypass,
                    };
                    let mut out = vec![0xa5; 512];
                    pack_integer(
                        PcmView::new(Samples::Interleaved(&input), 256, layout).unwrap(),
                        plan,
                        Gain::new(scalar, false).unwrap(),
                        &mut out,
                    )
                    .unwrap();
                    for (&x, bytes) in input.iter().zip(out.chunks_exact(2)) {
                        let expected = (f64::from(x) / 65536.0 * scalar) as i16;
                        assert_eq!(i16::from_le_bytes(bytes.try_into().unwrap()), expected);
                    }
                    let mut repeat = vec![0; 512];
                    pack_integer(
                        PcmView::new(Samples::Interleaved(&input), 256, layout).unwrap(),
                        plan,
                        Gain::new(scalar, false).unwrap(),
                        &mut repeat,
                    )
                    .unwrap();
                    assert_eq!(out, repeat);
                    pack_integer(
                        PcmView::new(Samples::Interleaved(&input), 256, layout).unwrap(),
                        plan,
                        Gain::new(scalar, true).unwrap(),
                        &mut repeat,
                    )
                    .unwrap();
                    assert!(repeat.iter().all(|&b| b == 0));
                }
            }
        }
    }
}
