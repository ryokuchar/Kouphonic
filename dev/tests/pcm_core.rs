use kouphonic_pcm_core::*;
use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;

#[path = "support/pcm_conversion.rs"]
mod pcm_conversion;
#[path = "support/pcm_copy_storage.rs"]
mod pcm_copy_storage;
#[path = "support/pcm_float_pack.rs"]
mod pcm_float_pack;
#[path = "support/pcm_exact_pack.rs"]
mod pcm_exact_pack;
#[path = "support/pcm_silence.rs"]
mod pcm_silence;

// Test-only allocator observation; production core has no global mutable state.
struct Observed;
thread_local! { static WATCH: Cell<bool> = const { Cell::new(false) }; static EVENTS: Cell<usize> = const { Cell::new(0) }; }
fn event() {
    if WATCH.try_with(Cell::get).unwrap_or(false) {
        EVENTS.with(|v| v.set(v.get() + 1));
    }
}
unsafe impl GlobalAlloc for Observed {
    unsafe fn alloc(&self, l: AllocLayout) -> *mut u8 {
        event();
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: AllocLayout) {
        event();
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: AllocLayout, n: usize) -> *mut u8 {
        event();
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOCATOR: Observed = Observed;

fn mono() -> Layout {
    Conventional::Mono.layout()
}
fn stereo() -> Layout {
    Conventional::Stereo.layout()
}
fn view<T: Copy>(samples: &[T], layout: Layout) -> PcmView<'_, T> {
    PcmView::new(
        Samples::Interleaved(samples),
        samples.len() / layout.channels(),
        layout,
    )
    .unwrap()
}
fn signed(bits: u8) -> NativeSample {
    NativeSample::Integer(IntegerSpec::new(32, bits, true, Alignment::Left).unwrap())
}
fn bypass_conditions() -> BypassConditions {
    BypassConditions {
        lossless_integer_decoder: true,
        policy: PrecisionPolicy::Adaptive,
        source_rate: 44100,
        output_rate: 44100,
        mutating_dsp: false,
        ramp_active: false,
    }
}
fn meta(layout: Layout, frames: usize) -> BlockMeta {
    BlockMeta {
        identity: Identity {
            source: 123,
            stream: 1,
            source_generation: 2,
            session: 3,
            spec_revision: 4,
            output_epoch: 5,
            device_generation: 6,
            settings_revision: 7,
            segment: 8,
            handoff_ticket: 9,
        },
        layout,
        rate: 48000,
        frames,
        presentation: FrameSpan {
            start: 17,
            frames: frames as u64,
        },
        output_span: FrameSpan {
            start: 18,
            frames: frames as u64,
        },
        source_frames_per_output_frame: Rational::new(1, 1).unwrap(),
        output_phase: Fraction::ZERO,
        active_channels: (1_u32 << layout.channels()) - 1,
    }
}

#[test]
fn conventional_sets_masks_orders_and_invalid_inputs() {
    let expected = [
        4, 3, 11, 7, 15, 51, 1539, 59, 1547, 55, 1543, 63, 1551, 1807, 1599,
    ];
    for (kind, mask) in Conventional::ALL.into_iter().zip(expected) {
        let layout = kind.layout();
        assert_eq!(layout.mask(), mask);
        let mut reversed = layout.speakers().to_vec();
        reversed.reverse();
        let permuted = Layout::with_mask(&reversed, mask).unwrap();
        assert!(permuted.same_set(layout));
        assert!(
            layout
                .speakers()
                .windows(2)
                .all(|s| (s[0] as u32) < s[1] as u32)
        );
    }
    assert_eq!(Layout::new(&[]), Err(Error::Layout));
    assert_eq!(Layout::new(&[Speaker::Fl, Speaker::Fl]), Err(Error::Layout));
    assert_eq!(
        Layout::new(&[Speaker::Bc]).unwrap().mask(),
        Speaker::Bc as u32
    );
    assert_eq!(Layout::from_mask(6).unwrap().channels(), 2);
    assert_eq!(Layout::from_mask(0x8000_0003), Err(Error::Layout));
    assert_eq!(
        Layout::with_mask(Conventional::FiveOneSide.layout().speakers(), 63),
        Err(Error::Layout)
    );
}

// Independent reference: raw role equations, then one global row normalization.
// Deliberately uses sqrt at runtime instead of production's coefficient constant.
fn oracle(source: Layout, mono_target: bool, include_lfe: bool) -> [[f64; 8]; 2] {
    let mut rows = [[0.0; 8]; 2];
    let k = 1.0 / 2.0_f64.sqrt();
    for (i, s) in source.speakers().iter().enumerate() {
        let pair = match s {
            Speaker::Fl => [1.0, 0.0],
            Speaker::Fr => [0.0, 1.0],
            Speaker::Fc => [k, k],
            Speaker::Sl | Speaker::Bl => [k, 0.0],
            Speaker::Sr | Speaker::Br => [0.0, k],
            Speaker::Bc => [0.5, 0.5],
            Speaker::Lfe if include_lfe => [0.5, 0.5],
            Speaker::Lfe => [0.0, 0.0],
            _ => panic!("No adopted fold oracle for additional positioned roles"),
        };
        rows[0][i] = pair[0];
        rows[1][i] = pair[1];
    }
    if mono_target {
        let right = rows[1];
        for (left, right) in rows[0].iter_mut().zip(right) {
            *left = (*left + right) / 2.0;
        }
        let g = 1.0 / rows[0].iter().sum::<f64>().max(1.0);
        for x in &mut rows[0] {
            *x *= g;
        }
    } else {
        let g = 1.0
            / rows[0]
                .iter()
                .sum::<f64>()
                .max(rows[1].iter().sum::<f64>())
                .max(1.0);
        for row in &mut rows {
            for x in row {
                *x *= g;
            }
        }
    }
    rows
}

#[test]
fn every_layout_impulse_matches_independent_f64_and_f32_oracle() {
    let mut cases = 0;
    for source_kind in Conventional::ALL {
        let source = source_kind.layout();
        for lfe in [IncludeLfe::Off, IncludeLfe::On] {
            for target in [mono(), stereo()] {
                let matrix = Matrix::<f64>::new(source, target, lfe).unwrap();
                let matrix32 = Matrix::<f32>::new(source, target, lfe).unwrap();
                let mut expected = oracle(source, target == mono(), lfe == IncludeLfe::On);
                if source == mono() {
                    expected[0][0] = 1.0;
                    expected[1][0] = 1.0;
                }
                // Stereo identity is unaffected by the ordinary downmix equations.
                for input_channel in 0..source.channels() {
                    let mut impulse = [0.0; 8];
                    impulse[input_channel] = 1.0;
                    let impulse32 = impulse.map(|v| v as f32);
                    let mut out = [0.0; 2];
                    let mut out32 = [0.0; 2];
                    matrix
                        .apply(
                            view(&impulse[..source.channels()], source),
                            &mut out[..target.channels()],
                        )
                        .unwrap();
                    matrix32
                        .apply(
                            view(&impulse32[..source.channels()], source),
                            &mut out32[..target.channels()],
                        )
                        .unwrap();
                    for row in 0..target.channels() {
                        assert!(
                            (out[row] - expected[row][input_channel]).abs() <= 1e-12,
                            "{source_kind:?} {lfe:?} {row} {input_channel}"
                        );
                        assert!(
                            (f64::from(out32[row]) - expected[row][input_channel]).abs() <= 2e-6
                        );
                    }
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 272);
}

#[test]
fn global_normalization_correlated_peaks_antiphase_and_headroom() {
    for source_kind in Conventional::ALL {
        for lfe in [IncludeLfe::Off, IncludeLfe::On] {
            for target in [mono(), stereo()] {
                let source = source_kind.layout();
                let matrix = Matrix::<f64>::new(source, target, lfe).unwrap();
                let samples = [1.0; 8];
                let mut out = [0.0; 2];
                matrix
                    .apply(
                        view(&samples[..source.channels()], source),
                        &mut out[..target.channels()],
                    )
                    .unwrap();
                assert!(
                    out[..target.channels()]
                        .iter()
                        .all(|v| v.abs() <= 1.0 + 1e-12)
                );
            }
        }
    }
    let matrix = Matrix::<f64>::new(stereo(), mono(), IncludeLfe::Off).unwrap();
    let mut mono_out = [9.0];
    matrix
        .apply(view(&[1.0, -1.0], stereo()), &mut mono_out)
        .unwrap();
    assert_eq!(mono_out, [0.0]);
    let identity = Matrix::<f64>::new(stereo(), stereo(), IncludeLfe::Off).unwrap();
    let mut headroom = [0.0; 2];
    identity
        .apply(view(&[2.0, -2.0], stereo()), &mut headroom)
        .unwrap();
    assert_eq!(headroom, [2.0, -2.0]);
    let mut packed = [0; 8];
    let stats = pack_float(
        view(&headroom, stereo()),
        Encoding::Float32,
        Gain::new(0.25, false).unwrap(),
        3,
        &mut packed,
    )
    .unwrap();
    assert_eq!(stats.clipped, 0);
    assert_eq!(f32::from_le_bytes(packed[..4].try_into().unwrap()), 0.5);
}

#[test]
fn native_layouts_including_five_one_side_back_preserve_order_and_lfe() {
    for kind in Conventional::ALL {
        let target = kind.layout();
        let mut order = target.speakers().to_vec();
        order.reverse();
        let source = Layout::new(&order).unwrap();
        for lfe in [IncludeLfe::Off, IncludeLfe::On] {
            let matrix = Matrix::<f64>::new(source, target, lfe).unwrap();
            assert_eq!(matrix.tier(), MappingTier::Exact);
            assert!(matrix.integer_exact());
            for (s, speaker) in source.speakers().iter().enumerate() {
                let mut impulse = [0.0; 8];
                impulse[s] = 1.0;
                let mut out = [0.0; 8];
                matrix
                    .apply(
                        view(&impulse[..source.channels()], source),
                        &mut out[..target.channels()],
                    )
                    .unwrap();
                for (r, v) in out[..target.channels()].iter().enumerate() {
                    assert_eq!(
                        *v,
                        if target.speakers()[r] == *speaker {
                            1.0
                        } else {
                            0.0
                        }
                    );
                }
            }
        }
    }
    let side = Conventional::FiveOneSide.layout();
    let back = Conventional::FiveOneBack.layout();
    assert!(!side.same_set(back));
    let fold = Matrix::<f64>::new(side, back, IncludeLfe::Off).unwrap();
    assert_eq!(fold.tier(), MappingTier::StereoFoldInserted);
    assert!(!fold.integer_exact());
    assert_eq!(
        fold.coefficient(
            back.index(Speaker::Bl).unwrap(),
            side.index(Speaker::Sl).unwrap()
        ),
        Some(0.0)
    );
}

#[test]
fn mono_image_and_lfe_toggle_follow_only_actual_folds() {
    for kind in Conventional::ALL {
        let target = kind.layout();
        let m = Matrix::<f64>::new(mono(), target, IncludeLfe::Off).unwrap();
        let mut out = [0.0; 8];
        m.apply(view(&[0.75], mono()), &mut out[..target.channels()])
            .unwrap();
        for (i, s) in target.speakers().iter().enumerate() {
            let active = if target.index(Speaker::Fc).is_some() {
                *s == Speaker::Fc
            } else {
                matches!(s, Speaker::Fl | Speaker::Fr)
            };
            assert_eq!(out[i], if active { 0.75 } else { 0.0 });
        }
    }
    let source = Conventional::SevenOne.layout();
    let mut input = [0.0; 8];
    input[source.index(Speaker::Lfe).unwrap()] = 1.0;
    for toggle in [IncludeLfe::Off, IncludeLfe::On] {
        let m = Matrix::<f64>::new(source, stereo(), toggle).unwrap();
        let mut out = [0.0; 2];
        m.apply(view(&input, source), &mut out).unwrap();
        let expected = if toggle == IncludeLfe::Off {
            0.0
        } else {
            0.5 / (1.5 + 3.0 / 2.0_f64.sqrt())
        };
        assert!((out[0] - expected).abs() < 1e-12);
        assert_eq!(out[0], out[1]);
    }
    assert_eq!(IncludeLfe::default(), IncludeLfe::Off);
}

#[test]
fn stereo_expansion_all_packs_gains_mutes_and_eq_mask_keep_positive_zero() {
    for kind in Conventional::ALL {
        let target = kind.layout();
        if !target.contains(stereo()) {
            continue;
        }
        let m = Matrix::<f64>::new(stereo(), target, IncludeLfe::On).unwrap();
        let mut out = [0.0; 8];
        m.apply(
            view(&[-0.25, 0.75], stereo()),
            &mut out[..target.channels()],
        )
        .unwrap();
        assert_eq!(m.active_channels(), 3);
        assert_eq!(m.eq_channels(), 3);
        let m32 = Matrix::<f32>::new(stereo(), target, IncludeLfe::Off).unwrap();
        let mut out32 = [0.0_f32; 8];
        m32.apply(
            view(&[-0.25_f32, 0.75], stereo()),
            &mut out32[..target.channels()],
        )
        .unwrap();
        let mut out_integer = [0; 8];
        m.apply_integer(
            view(&[i32::MIN, i32::MAX], stereo()),
            &mut out_integer[..target.channels()],
        )
        .unwrap();
        for (i, s) in target.speakers().iter().enumerate() {
            if !matches!(s, Speaker::Fl | Speaker::Fr) {
                assert_eq!(out[i].to_bits(), 0);
                assert_eq!(out32[i].to_bits(), 0);
                assert_eq!(out_integer[i], 0);
                out[i] = 0.125;
                out32[i] = 0.125;
                out_integer[i] = 0x1000_0000;
            }
        }
        for encoding in [
            Encoding::Pcm16,
            Encoding::Pcm24,
            Encoding::Pcm24In32,
            Encoding::Pcm32,
            Encoding::Float32,
            Encoding::Float64,
        ] {
            for (gain, mute) in [(1.0, false), (0.2, false), (0.0, false), (1.0, true)] {
                let mut bytes = [0xcc; 64];
                let len = target.channels() * encoding.bytes();
                pack_float(
                    view(&out[..target.channels()], target),
                    encoding,
                    Gain::new(gain, mute).unwrap(),
                    m.active_channels(),
                    &mut bytes[..len],
                )
                .unwrap();
                for (c, s) in target.speakers().iter().enumerate() {
                    if mute || !matches!(s, Speaker::Fl | Speaker::Fr) {
                        assert!(
                            bytes[c * encoding.bytes()..(c + 1) * encoding.bytes()]
                                .iter()
                                .all(|b| *b == 0)
                        );
                    }
                }
                pack_float(
                    view(&out32[..target.channels()], target),
                    encoding,
                    Gain::new(gain as f32, mute).unwrap(),
                    3,
                    &mut bytes[..len],
                )
                .unwrap();
                for (c, s) in target.speakers().iter().enumerate() {
                    if mute || !matches!(s, Speaker::Fl | Speaker::Fr) {
                        assert!(
                            bytes[c * encoding.bytes()..(c + 1) * encoding.bytes()]
                                .iter()
                                .all(|b| *b == 0)
                        );
                    }
                }
                pack_integer(
                    view(&out_integer[..target.channels()], target),
                    IntegerPack {
                        valid_bits: 32,
                        policy: PrecisionPolicy::Adaptive,
                        encoding,
                        active_channels: 3,
                        allow_bypass: true,
                    },
                    Gain::new(gain, mute).unwrap(),
                    &mut bytes[..len],
                )
                .unwrap();
                for (c, s) in target.speakers().iter().enumerate() {
                    if mute || !matches!(s, Speaker::Fl | Speaker::Fr) {
                        assert!(
                            bytes[c * encoding.bytes()..(c + 1) * encoding.bytes()]
                                .iter()
                                .all(|b| *b == 0)
                        );
                    }
                }
            }
        }
    }
    let native = Matrix::<f64>::new(
        Conventional::FiveOneSide.layout(),
        Conventional::FiveOneSide.layout(),
        IncludeLfe::Off,
    )
    .unwrap();
    assert_eq!(native.eq_channels(), 0b110111);
    assert_eq!(native.active_channels(), 0b111111);
}

#[test]
fn precision_selection_copy_boundaries_and_native_valid_bits() {
    for (bits, expected) in [
        (8, Precision::F32),
        (16, Precision::F32),
        (24, Precision::F32),
        (25, Precision::F64),
        (32, Precision::F64),
    ] {
        assert_eq!(
            PrecisionPolicy::Adaptive.select(signed(bits), false),
            expected
        );
        assert_eq!(
            PrecisionPolicy::ForceF64.select(signed(bits), false),
            Precision::F64
        );
    }
    assert_eq!(
        PrecisionPolicy::Adaptive.select(NativeSample::F64, false),
        Precision::F64
    );
    let small = 1.0_f64 + 2.0_f64.powi(-40);
    let mut dst64 = [0.0; 2];
    let mut dst32 = [0.0_f32; 2];
    copy_float(
        NativeFloatView::F64(view(&[small, -small], stereo())),
        PrecisionPolicy::Adaptive,
        false,
        &mut dst64,
    )
    .unwrap();
    assert_eq!(dst64[0], small);
    assert_eq!(
        copy_float(
            NativeFloatView::F64(view(&[small, -small], stereo())),
            PrecisionPolicy::Adaptive,
            false,
            &mut dst32
        ),
        Err(Error::Precision)
    );
    let native = [0.1_f32, -0.1];
    copy_float(
        NativeFloatView::F32(view(&native, stereo())),
        PrecisionPolicy::ForceF64,
        false,
        &mut dst64,
    )
    .unwrap();
    assert_eq!(dst64[0], f64::from(native[0]));
    assert_eq!(
        copy_float(
            NativeFloatView::F32(view(&native, stereo())),
            PrecisionPolicy::ForceF64,
            false,
            &mut dst32
        ),
        Err(Error::Precision)
    );
    integer_to_float(
        view(&[i32::MAX, i32::MIN], stereo()),
        32,
        PrecisionPolicy::Adaptive,
        &mut dst64,
    )
    .unwrap();
    assert_eq!(dst64, [2147483647.0 / 2147483648.0, -1.0]);
    assert_eq!(
        integer_to_float(
            view(&[256, -256], stereo()),
            24,
            PrecisionPolicy::ForceF64,
            &mut dst32
        ),
        Err(Error::Precision)
    );
    assert_eq!(
        integer_to_float(
            view(&[1, -256], stereo()),
            24,
            PrecisionPolicy::Adaptive,
            &mut dst32
        ),
        Err(Error::Format)
    );
}

#[test]
fn integer_normalization_signedness_alignment_padding_and_u8() {
    let left = IntegerSpec::new(32, 24, true, Alignment::Left).unwrap();
    let right = IntegerSpec::new(32, 24, true, Alignment::Right).unwrap();
    assert_eq!(left.normalize(0x7fff_ffab), 0x7fff_ff00);
    assert_eq!(left.normalize(0x8000_00ff), i32::MIN);
    assert_eq!(right.normalize(0x0080_0000), i32::MIN);
    assert_eq!(right.normalize(0xff7f_ffff), 0x7fff_ff00);
    let u8spec = IntegerSpec::new(8, 8, false, Alignment::Right).unwrap();
    assert_eq!(u8spec.normalize(0), i32::MIN);
    assert_eq!(u8spec.normalize(128), 0);
    assert_eq!(u8spec.normalize(255), 0x7f00_0000);
    assert_eq!(
        IntegerSpec::new(16, 24, true, Alignment::Left),
        Err(Error::Format)
    );
    assert_eq!(
        IntegerSpec::new(16, 16, false, Alignment::Right),
        Err(Error::Format)
    );
    assert_eq!(
        IntegerSpec::new(32, 32, true, Alignment::Left)
            .unwrap()
            .normalize(0x8000_0000),
        i32::MIN
    );
}

#[test]
fn integer_bypass_requires_fresh_exact_conditions_and_fixed_encoding() {
    let matrix = Matrix::<f64>::new(
        stereo(),
        Conventional::FiveOneSide.layout(),
        IncludeLfe::Off,
    )
    .unwrap();
    let conditions = bypass_conditions();
    assert!(integer_bypass(
        signed(32),
        &matrix,
        Encoding::Pcm32,
        Gain::new(1.0, false).unwrap(),
        conditions
    ));
    for gain in [
        Gain::new(0.2, false).unwrap(),
        Gain::new(1.0, true).unwrap(),
    ] {
        assert!(!integer_bypass(
            signed(24),
            &matrix,
            Encoding::Pcm32,
            gain,
            conditions
        ));
    }
    for modified in [
        BypassConditions {
            policy: PrecisionPolicy::ForceF64,
            ..conditions
        },
        BypassConditions {
            output_rate: 48000,
            ..conditions
        },
        BypassConditions {
            mutating_dsp: true,
            ..conditions
        },
        BypassConditions {
            ramp_active: true,
            ..conditions
        },
        BypassConditions {
            lossless_integer_decoder: false,
            ..conditions
        },
    ] {
        assert!(!integer_bypass(
            signed(24),
            &matrix,
            Encoding::Pcm32,
            Gain::new(1.0, false).unwrap(),
            modified
        ));
    }
    for encoding in [Encoding::Pcm16, Encoding::Float32, Encoding::Float64] {
        assert!(!integer_bypass(
            signed(24),
            &matrix,
            encoding,
            Gain::new(1.0, false).unwrap(),
            conditions
        ));
    }
    let downmix = Matrix::<f64>::new(
        Conventional::FiveOneSide.layout(),
        stereo(),
        IncludeLfe::Off,
    )
    .unwrap();
    assert!(!integer_bypass(
        signed(24),
        &downmix,
        Encoding::Pcm32,
        Gain::new(1.0, false).unwrap(),
        conditions
    ));
    assert!(!integer_bypass(
        NativeSample::F32,
        &matrix,
        Encoding::Pcm32,
        Gain::new(1.0, false).unwrap(),
        conditions
    ));
}

#[test]
fn exact_integer_packing_adjacent_endpoints_and_padding() {
    for encoding in [
        Encoding::Pcm16,
        Encoding::Pcm24,
        Encoding::Pcm24In32,
        Encoding::Pcm32,
    ] {
        let bits = encoding.valid_bits();
        let shift = 32 - bits;
        let max = i32::MAX & (u32::MAX << shift) as i32;
        let samples = [
            i32::MIN,
            i32::MIN + (1_i32 << shift),
            -(1_i32 << shift),
            0,
            1_i32 << shift,
            max - (1_i32 << shift),
            max,
        ];
        let mut out = [0xcc; 28];
        let len = samples.len() * encoding.bytes();
        pack_integer(
            view(&samples, mono()),
            IntegerPack {
                valid_bits: bits,
                policy: PrecisionPolicy::Adaptive,
                encoding,
                active_channels: 1,
                allow_bypass: true,
            },
            Gain::new(1.0, false).unwrap(),
            &mut out[..len],
        )
        .unwrap();
        for (i, actual) in out[..len].chunks_exact(encoding.bytes()).enumerate() {
            let mut expected = i64::from(samples[i]) >> (32 - bits);
            if encoding == Encoding::Pcm24In32 {
                expected <<= 8;
            }
            assert_eq!(actual, &expected.to_le_bytes()[..encoding.bytes()]);
            if encoding == Encoding::Pcm24In32 {
                assert_eq!(actual[0], 0);
            }
        }
    }
    let mut out = [0; 8];
    pack_integer(
        view(&[i32::MAX, i32::MAX - 1], stereo()),
        IntegerPack {
            valid_bits: 32,
            policy: PrecisionPolicy::Adaptive,
            encoding: Encoding::Pcm32,
            active_channels: 3,
            allow_bypass: true,
        },
        Gain::new(1.0, false).unwrap(),
        &mut out,
    )
    .unwrap();
    assert_ne!(out[..4], out[4..]);
}

#[test]
fn half_lsb_ties_saturation_float_limits_and_padding() {
    for encoding in [
        Encoding::Pcm16,
        Encoding::Pcm24,
        Encoding::Pcm24In32,
        Encoding::Pcm32,
    ] {
        let scale = (1_u64 << (encoding.valid_bits() - 1)) as f64;
        let input = [
            0.5 / scale,
            -0.5 / scale,
            1.5 / scale,
            -1.5 / scale,
            -1.0,
            1.0,
            2.0,
            -2.0,
        ];
        let mut output = [0xcc; 32];
        let stats = pack_float(
            view(&input, mono()),
            encoding,
            Gain::new(1.0, false).unwrap(),
            1,
            &mut output[..input.len() * encoding.bytes()],
        )
        .unwrap();
        assert_eq!(stats.clipped, 3);
        for (bytes, expected) in output
            .chunks_exact(encoding.bytes())
            .take(input.len())
            .zip([
                1,
                -1,
                2,
                -2,
                -(scale as i64),
                scale as i64 - 1,
                scale as i64 - 1,
                -(scale as i64),
            ])
        {
            let expected = if encoding == Encoding::Pcm24In32 {
                expected << 8
            } else {
                expected
            };
            assert_eq!(bytes, &expected.to_le_bytes()[..encoding.bytes()]);
        }
    }
    let mut bytes = [0; 32];
    let stats = pack_float(
        view(&[2.0, -2.0, -0.0, 0.25], mono()),
        Encoding::Float64,
        Gain::new(1.0, false).unwrap(),
        1,
        &mut bytes,
    )
    .unwrap();
    assert_eq!(stats.clipped, 2);
    let got = core::array::from_fn::<_, 4, _>(|i| {
        f64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap())
    });
    assert_eq!(got, [1.0, -1.0, 0.0, 0.25]);
    assert_eq!(got[2].to_bits(), 0);
}

#[test]
fn live_gain_mute_disqualifies_queued_integer_bypass_immediately() {
    let samples = [i32::MAX, i32::MIN];
    let mut bytes = [0; 8];
    pack_integer(
        view(&samples, stereo()),
        IntegerPack {
            valid_bits: 32,
            policy: PrecisionPolicy::Adaptive,
            encoding: Encoding::Pcm32,
            active_channels: 3,
            allow_bypass: true,
        },
        Gain::new(0.25, false).unwrap(),
        &mut bytes,
    )
    .unwrap();
    assert_eq!(
        i32::from_le_bytes(bytes[..4].try_into().unwrap()),
        536870912
    );
    assert_eq!(
        i32::from_le_bytes(bytes[4..].try_into().unwrap()),
        -536870912
    );
    pack_integer(
        view(&samples, stereo()),
        IntegerPack {
            valid_bits: 32,
            policy: PrecisionPolicy::Adaptive,
            encoding: Encoding::Pcm32,
            active_channels: 3,
            allow_bypass: true,
        },
        Gain::new(1.0, true).unwrap(),
        &mut bytes,
    )
    .unwrap();
    assert_eq!(bytes, [0; 8]);
    assert_eq!(
        pack_integer(
            view(&samples, stereo()),
            IntegerPack {
                valid_bits: 32,
                policy: PrecisionPolicy::ForceF64,
                encoding: Encoding::Pcm32,
                active_channels: 3,
                allow_bypass: true
            },
            Gain::new(1.0, false).unwrap(),
            &mut bytes
        ),
        Err(Error::Precision)
    );
    assert_eq!(required_gain_precision(24), Ok(Precision::F32));
    assert_eq!(required_gain_precision(32), Ok(Precision::F64));
}

#[test]
fn planar_interleaved_permutations_and_precision_preserve_samples() {
    let layout = Layout::new(&[Speaker::Fr, Speaker::Fl]).unwrap();
    let left = [1.0_f64, 2.0, 3.0];
    let right = [-1.0, -2.0, -3.0];
    let planes = [&left[..], &right[..]];
    let input = PcmView::new(Samples::Planar(&planes), 3, layout).unwrap();
    let mut interleaved = [0.0; 6];
    input.copy_interleaved(&mut interleaved).unwrap();
    assert_eq!(interleaved, [1.0, -1.0, 2.0, -2.0, 3.0, -3.0]);
    let mut a = [0.0; 3];
    let mut b = [0.0; 3];
    view(&interleaved, layout)
        .copy_planar(&mut [&mut a, &mut b])
        .unwrap();
    assert_eq!(a, left);
    assert_eq!(b, right);
    let matrix = Matrix::<f64>::new(layout, stereo(), IncludeLfe::Off).unwrap();
    matrix.apply(input, &mut interleaved).unwrap();
    assert_eq!(interleaved, [-1.0, 1.0, -2.0, 2.0, -3.0, 3.0]);
    let mut ints = [0; 2];
    matrix
        .apply_integer(view(&[i32::MIN, i32::MAX], layout), &mut ints)
        .unwrap();
    assert_eq!(ints, [i32::MAX, i32::MIN]);
}

#[test]
fn nonfinite_capacity_and_stage_overflow_fail_visibly_without_packing_writes() {
    let mut bytes = [0xcc; 8];
    let original = bytes;
    for sample in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            pack_float(
                view(&[sample, 0.0], stereo()),
                Encoding::Float32,
                Gain::new(1.0, false).unwrap(),
                3,
                &mut bytes
            ),
            Err(Error::NonFinite)
        );
        assert_eq!(bytes, original);
    }
    assert_eq!(
        pack_float(
            view(&[f64::MAX, 0.0], stereo()),
            Encoding::Float32,
            Gain::new(2.0, false).unwrap(),
            3,
            &mut bytes
        ),
        Err(Error::NonFinite)
    );
    assert_eq!(bytes, original);
    assert_eq!(
        pack_float(
            view(&[0.0, 0.0], stereo()),
            Encoding::Float32,
            Gain::new(1.0, false).unwrap(),
            4,
            &mut bytes
        ),
        Err(Error::Layout)
    );
    assert_eq!(bytes, original);
    assert_eq!(
        pack_float(
            view(&[0.0, 0.0], stereo()),
            Encoding::Float64,
            Gain::new(1.0, false).unwrap(),
            3,
            &mut bytes
        ),
        Err(Error::Capacity)
    );
    assert_eq!(bytes, original);
    assert!(matches!(Gain::new(f64::NAN, false), Err(Error::NonFinite)));
    assert!(matches!(Gain::new(-1.0, false), Err(Error::Format)));
    let m = Matrix::<f64>::new(mono(), stereo(), IncludeLfe::Off).unwrap();
    assert_eq!(
        m.apply(view(&[f64::INFINITY], mono()), &mut [0.0; 2]),
        Err(Error::NonFinite)
    );
    assert!(PcmView::new(Samples::Interleaved(&[0.0_f32; 3]), 2, stereo()).is_err());
    assert!(PcmView::new(Samples::Planar(&[&[0.0_f64][..], &[]]), 1, stereo()).is_err());
}

#[test]
fn checked_math_bounds_overflow_alignment_and_frame_views() {
    assert_eq!(sample_count(usize::MAX, 8), Err(Error::Overflow));
    assert_eq!(sample_count(1, 0), Err(Error::Layout));
    assert_eq!(byte_count(usize::MAX / 2, 2, 8), Err(Error::Overflow));
    assert_eq!(byte_count(1, 2, 5), Err(Error::Format));
    assert_eq!(align_up(65, 64), Ok(128));
    assert_eq!(align_up(usize::MAX, 64), Err(Error::Overflow));
    assert_eq!(align_up(0, 128), Err(Error::Capacity));
    assert_eq!(align_up(1, 3), Err(Error::Capacity));
    assert!(PcmView::<f64>::new(Samples::Interleaved(&[]), usize::MAX, stereo()).is_err());
    let too_many = vec![0_u8; SCRATCH_BYTES + 1];
    assert!(PcmView::new(Samples::Interleaved(&too_many), SCRATCH_BYTES + 1, mono()).is_err());
    assert_eq!(
        FrameSpan {
            start: u64::MAX,
            frames: 1
        }
        .end(),
        Err(Error::Overflow)
    );
    assert!(Fraction::new(1, 1).is_err());
    assert!(Rational::new(1, 0).is_err());
}

#[test]
fn pool_byte_and_half_second_admission_actual_width_and_force_policy() {
    let layout = Conventional::SevenOne.layout();
    let reps = [Representation::F64; 8];
    assert_eq!(PoolPlan::maximum_frames(layout, 384000, reps), Ok(4096));
    assert_eq!(
        PoolPlan::new(layout, 384000, reps, 4096)
            .unwrap()
            .charged_bytes(),
        2 * 1024 * 1024
    );
    assert!(PoolPlan::new(layout, 384000, reps, 4097).is_err());
    assert_eq!(PoolPlan::maximum_frames(layout, 48000, reps), Ok(3000));
    assert!(PoolPlan::new(layout, 48000, reps, 3001).is_err());
    assert!(PoolPlan::new(layout, 48000, reps, 0).is_err());
    assert!(PoolPlan::new(layout, 48000, reps, usize::MAX).is_err());
    assert!(PoolPlan::new(layout, 1, reps, 1).is_err());
    assert!(PoolPlan::new(layout, 48000, [Representation::I32 { valid_bits: 0 }; 8], 1).is_err());
    assert!(
        PoolPlan::for_policy(
            layout,
            48000,
            [Representation::F32; 8],
            1,
            PrecisionPolicy::ForceF64
        )
        .is_err()
    );
    assert!(PoolPlan::for_policy(layout, 48000, reps, 1, PrecisionPolicy::ForceF64).is_ok());
    let mix = [
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F64,
        Representation::F64,
    ];
    assert!(
        PoolPlan::new(layout, 384000, mix, 4096)
            .unwrap()
            .charged_bytes()
            < POOL_BYTES
    );
}

#[test]
fn pool_publication_fences_every_identity_recycle_and_exhaustion() {
    let mut pool =
        BlockPool::new(PoolPlan::new(stereo(), 48000, [Representation::F64; 8], 128).unwrap())
            .unwrap();
    let token = pool.checkout(Representation::F64).unwrap();
    let metadata = meta(stereo(), 4);
    assert!(pool.prepared(&token, metadata.identity).is_err());
    if let StorageMut::F64(data) = pool.storage_mut(&token).unwrap() {
        data[..8].copy_from_slice(&[0.25; 8]);
    } else {
        panic!();
    }
    pool.publish(&token, metadata).unwrap();
    assert_eq!(
        pool.prepared(&token, metadata.identity).unwrap().metadata(),
        Some(&metadata)
    );
    assert!(pool.storage_mut(&token).is_err());
    assert!(pool.publish(&token, metadata).is_err());
    let id = metadata.identity;
    for changed in [
        Identity { source: 124, ..id },
        Identity { stream: 2, ..id },
        Identity {
            source_generation: 3,
            ..id
        },
        Identity { session: 4, ..id },
        Identity {
            spec_revision: 5,
            ..id
        },
        Identity {
            output_epoch: 6,
            ..id
        },
        Identity {
            device_generation: 7,
            ..id
        },
        Identity {
            settings_revision: 8,
            ..id
        },
        Identity { segment: 9, ..id },
        Identity {
            handoff_ticket: 10,
            ..id
        },
    ] {
        assert!(pool.prepared(&token, changed).is_err());
    }
    pool.recycle(&token).unwrap();
    assert!(pool.recycle(&token).is_err());
    let new_token = pool.checkout(Representation::F64).unwrap();
    assert_ne!(token, new_token);
    assert!(pool.storage_mut(&token).is_err());
    let mut tokens = vec![new_token];
    for _ in 1..8 {
        tokens.push(pool.checkout(Representation::F64).unwrap());
    }
    assert_eq!(pool.checkout(Representation::F64), Err(Error::PoolFull));
    for t in tokens {
        pool.recycle(&t).unwrap();
    }
}

#[test]
fn invalid_block_metadata_and_handoff_capacity_are_rejected() {
    let mut pool =
        BlockPool::new(PoolPlan::new(stereo(), 48000, [Representation::F64; 8], 128).unwrap())
            .unwrap();
    let token = pool.checkout(Representation::F64).unwrap();
    let valid = meta(stereo(), 4);
    for invalid in [
        BlockMeta { frames: 0, ..valid },
        BlockMeta {
            frames: 129,
            output_span: FrameSpan {
                start: 0,
                frames: 129,
            },
            ..valid
        },
        BlockMeta {
            rate: 44100,
            ..valid
        },
        BlockMeta {
            layout: mono(),
            ..valid
        },
        BlockMeta {
            active_channels: 4,
            ..valid
        },
        BlockMeta {
            output_span: FrameSpan {
                start: u64::MAX,
                frames: 4,
            },
            ..valid
        },
    ] {
        assert!(pool.publish(&token, invalid).is_err());
    }
    pool.recycle(&token).unwrap();
    assert!(pool.admit_handoff(Representation::F64, 256, 512).is_ok());
    assert!(pool.admit_handoff(Representation::F64, 257, 512).is_err());
    assert!(
        pool.admit_handoff(Representation::F64, 1, 512 * 1024 + 1)
            .is_err()
    );
    let mut tokens = Vec::new();
    for _ in 0..6 {
        tokens.push(pool.checkout(Representation::F64).unwrap());
    }
    assert!(pool.admit_handoff(Representation::F64, 256, 512).is_ok());
    tokens.push(pool.checkout(Representation::F64).unwrap());
    assert!(pool.admit_handoff(Representation::F64, 1, 512).is_err());
    assert!(pool.admit_handoff(Representation::F32, 1, 512).is_err());
}

#[test]
fn adjacent_mixed_representation_segments_share_one_pool_without_epoch_change() {
    let reps = [
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F64,
        Representation::F64,
    ];
    let mut pool = BlockPool::new(PoolPlan::new(stereo(), 48000, reps, 128).unwrap()).unwrap();
    let a = pool.checkout(Representation::F32).unwrap();
    let b = pool.checkout(Representation::F64).unwrap();
    let am = meta(stereo(), 8);
    let bm = BlockMeta {
        identity: Identity {
            source: 456,
            segment: am.identity.segment + 1,
            handoff_ticket: 10,
            ..am.identity
        },
        presentation: FrameSpan {
            start: 0,
            frames: 8,
        },
        output_span: FrameSpan {
            start: am.output_span.end().unwrap(),
            frames: 8,
        },
        output_phase: Fraction::new(1, 3).unwrap(),
        ..am
    };
    pool.publish(&a, am).unwrap();
    pool.publish(&b, bm).unwrap();
    assert_eq!(
        pool.prepared(&a, am.identity).unwrap().representation(),
        Representation::F32
    );
    assert_eq!(
        pool.prepared(&b, bm.identity).unwrap().representation(),
        Representation::F64
    );
    assert_eq!(am.identity.output_epoch, bm.identity.output_epoch);
    assert_ne!(am.identity.segment, bm.identity.segment);
    assert!(pool.prepared(&a, bm.identity).is_err());
}

#[test]
fn presentation_spec_retains_native_precision_trim_unknown_total_and_revision() {
    let pcm = view(&[0.25_f64, 0.5], stereo());
    let spec = StreamSpec {
        rate: 44100,
        layout: stereo(),
        native: signed(32),
        organization: Organization::Planar,
        exact_presentation_total: None,
        trim_owner: TrimOwner::Ffmpeg,
        trim: TrimStatus::Unavailable,
        timebase: Rational::new(1, 44100).unwrap(),
        revision: 4,
    };
    let mut chunk = PresentationChunk {
        pcm,
        spec,
        identity: Identity {
            spec_revision: 4,
            ..Identity::default()
        },
        presentation: FrameSpan {
            start: 99,
            frames: 1,
        },
    };
    chunk.validate().unwrap();
    assert_eq!(chunk.spec.exact_presentation_total, None);
    assert_eq!(chunk.spec.native, signed(32));
    chunk.spec.exact_presentation_total = Some(99);
    assert!(chunk.validate().is_err());
    chunk.spec.exact_presentation_total = Some(100);
    chunk.validate().unwrap();
    chunk.identity.spec_revision = 3;
    assert_eq!(chunk.validate(), Err(Error::Identity));
}

#[test]
fn bounded_transform_pack_copy_and_pool_reuse_allocate_and_free_nothing() {
    let matrix = Matrix::<f64>::new(
        stereo(),
        Conventional::FiveOneSide.layout(),
        IncludeLfe::Off,
    )
    .unwrap();
    let mut transformed = [0.0; 12];
    let mut packed = [0; 96];
    let mut pool =
        BlockPool::new(PoolPlan::new(stereo(), 48000, [Representation::F64; 8], 128).unwrap())
            .unwrap();
    let metadata = meta(stereo(), 2);
    let matrix32 = Matrix::<f32>::new(stereo(), stereo(), IncludeLfe::Off).unwrap();
    let mut float32 = [0.0_f32; 4];
    let mut bytes32 = [0; 16];
    let mut integer_samples = [0; 4];
    let exact = Matrix::<f64>::new(stereo(), stereo(), IncludeLfe::Off).unwrap();
    let mut integers = BlockPool::new(
        PoolPlan::new(
            stereo(),
            48000,
            [Representation::I32 { valid_bits: 32 }; 8],
            128,
        )
        .unwrap(),
    )
    .unwrap();
    let retired = {
        let mut old =
            BlockPool::new(PoolPlan::new(stereo(), 48000, [Representation::F64; 8], 128).unwrap())
                .unwrap();
        let token = old.checkout(Representation::F64).unwrap();
        old.recycle(&token).unwrap();
        token
    };
    EVENTS.with(|v| v.set(0));
    WATCH.with(|v| v.set(true));
    for _ in 0..128 {
        integer_to_float(
            view(&[i32::MIN, i32::MAX, i32::MIN, i32::MAX], stereo()),
            32,
            PrecisionPolicy::Adaptive,
            &mut [0.0_f64; 4],
        )
        .unwrap();
        copy_float(
            NativeFloatView::F32(view(&[0.25_f32, -0.5, 0.75, -1.0], stereo())),
            PrecisionPolicy::Adaptive,
            false,
            &mut float32,
        )
        .unwrap();
        let source32 = float32;
        matrix32
            .apply(view(&source32, stereo()), &mut float32)
            .unwrap();
        pack_float(
            view(&float32, stereo()),
            Encoding::Float32,
            Gain::new(0.2_f32, false).unwrap(),
            3,
            &mut bytes32,
        )
        .unwrap();
        exact
            .apply_integer(
                view(&[i32::MIN, i32::MAX, i32::MIN, i32::MAX], stereo()),
                &mut integer_samples,
            )
            .unwrap();
        pack_integer(
            view(&integer_samples, stereo()),
            IntegerPack {
                valid_bits: 32,
                policy: PrecisionPolicy::Adaptive,
                encoding: Encoding::Pcm32,
                active_channels: 3,
                allow_bypass: true,
            },
            Gain::new(0.2, false).unwrap(),
            &mut bytes32,
        )
        .unwrap();
        let integer_slot = integers
            .checkout(Representation::I32 { valid_bits: 32 })
            .unwrap();
        if let StorageMut::I32(data) = integers.storage_mut(&integer_slot).unwrap() {
            data[..4].copy_from_slice(&integer_samples);
        } else {
            panic!();
        }
        integers.publish(&integer_slot, metadata).unwrap();
        integers
            .prepared(&integer_slot, metadata.identity)
            .unwrap()
            .samples()
            .unwrap();
        integers.recycle(&integer_slot).unwrap();
        matrix
            .apply(view(&[0.25, -0.5, 0.75, -1.0], stereo()), &mut transformed)
            .unwrap();
        pack_float(
            view(&transformed, Conventional::FiveOneSide.layout()),
            Encoding::Float64,
            Gain::new(0.2, false).unwrap(),
            3,
            &mut packed,
        )
        .unwrap();
        let token = pool.checkout(Representation::F64).unwrap();
        let duplicate = token.clone();
        drop(duplicate);
        let retired_duplicate = retired.clone();
        drop(retired_duplicate);
        assert!(matches!(pool.storage_mut(&retired), Err(Error::StaleSlot)));
        assert_eq!(pool.publish(&retired, metadata), Err(Error::StaleSlot));
        assert!(matches!(
            pool.prepared(&retired, metadata.identity),
            Err(Error::StaleSlot)
        ));
        assert_eq!(pool.recycle(&retired), Err(Error::StaleSlot));
        if let StorageMut::F64(storage) = pool.storage_mut(&token).unwrap() {
            storage[..4].copy_from_slice(&[0.25, -0.5, 0.75, -1.0]);
        } else {
            panic!();
        }
        pool.publish(&token, metadata).unwrap();
        let _ = pool.prepared(&token, metadata.identity).unwrap();
        pool.recycle(&token).unwrap();
        let reserved = pool.reserve_handoff(Representation::F64, 128, 128).unwrap();
        pool.recycle(&reserved[0]).unwrap();
        pool.recycle(&reserved[1]).unwrap();
    }
    WATCH.with(|v| v.set(false));
    assert_eq!(EVENTS.with(Cell::get), 0);
}

#[test]
fn encoding_preference_keeps_explicit_choices_and_native_precision() {
    use Encoding::*;
    assert_eq!(
        encoding_order(signed(24), Precision::F32, None),
        [
            Some(Pcm24),
            Some(Pcm24In32),
            Some(Pcm32),
            Some(Float32),
            Some(Float64),
            Some(Pcm16)
        ]
    );
    assert_eq!(
        encoding_order(signed(32), Precision::F64, None),
        [
            Some(Pcm32),
            Some(Float64),
            Some(Float32),
            Some(Pcm24),
            Some(Pcm24In32),
            Some(Pcm16)
        ]
    );
    assert_eq!(
        encoding_order(NativeSample::F64, Precision::F64, None),
        [
            Some(Float64),
            Some(Float32),
            Some(Pcm32),
            Some(Pcm24),
            Some(Pcm24In32),
            Some(Pcm16)
        ]
    );
    assert_eq!(
        encoding_order(signed(32), Precision::F64, Some(Pcm16)),
        [Some(Pcm16), None, None, None, None, None]
    );
    assert!(
        MappingTier::Exact < MappingTier::ZeroInsertion
            && MappingTier::ZeroInsertion < MappingTier::StereoFold
            && MappingTier::StereoFold < MappingTier::StereoFoldInserted
            && MappingTier::StereoFoldInserted < MappingTier::MonoFold
    );
}

#[test]
fn f64_low_bits_survive_matrix_gain_pool_and_single_final_float_pack() {
    let x = 0.5 + 2.0_f64.powi(-40);
    let mut copied = [0.0; 2];
    copy_float(
        NativeFloatView::F64(view(&[x, -x], stereo())),
        PrecisionPolicy::ForceF64,
        false,
        &mut copied,
    )
    .unwrap();
    let matrix = Matrix::<f64>::new(stereo(), stereo(), IncludeLfe::Off).unwrap();
    let mut mapped = [0.0; 2];
    matrix.apply(view(&copied, stereo()), &mut mapped).unwrap();
    let plan = PoolPlan::for_policy(
        stereo(),
        48000,
        [Representation::F64; 8],
        2,
        PrecisionPolicy::ForceF64,
    )
    .unwrap();
    let mut pool = BlockPool::new(plan).unwrap();
    let slot = pool.checkout(Representation::F64).unwrap();
    if let StorageMut::F64(data) = pool.storage_mut(&slot).unwrap() {
        data[..2].copy_from_slice(&mapped);
    } else {
        panic!();
    }
    let metadata = meta(stereo(), 1);
    pool.publish(&slot, metadata).unwrap();
    let mut bytes = [0; 16];
    if let PreparedView::F64(pcm) = pool
        .prepared(&slot, metadata.identity)
        .unwrap()
        .samples()
        .unwrap()
    {
        assert_eq!(pcm.frames(), 1);
        pack_float(
            pcm,
            Encoding::Float64,
            Gain::new(0.5, false).unwrap(),
            3,
            &mut bytes,
        )
        .unwrap();
    } else {
        panic!();
    }
    let actual = f64::from_le_bytes(bytes[..8].try_into().unwrap());
    assert_eq!(actual, x * 0.5);
    assert_ne!(actual, f64::from((x as f32) * 0.5));
}

#[test]
fn native_period_caps_are_independent_of_pool_and_decoded_chunk_caps() {
    assert!(StagingPlan::new(65_536, mono(), Encoding::Float64, Representation::F64).is_ok());
    assert!(StagingPlan::new(65_537, mono(), Encoding::Float64, Representation::F64).is_err());
    assert!(StagingPlan::new(131_072, mono(), Encoding::Pcm16, Representation::F64).is_ok());
    assert!(StagingPlan::new(131_073, mono(), Encoding::Pcm16, Representation::F64).is_err());
    let input = vec![0.0_f64; 65_536];
    let mut bytes = vec![0; 512 * 1024];
    pack_float(
        view(&input, mono()),
        Encoding::Float64,
        Gain::new(1.0, false).unwrap(),
        1,
        &mut bytes,
    )
    .unwrap();
    let input = vec![0.0_f64; 65_537];
    let mut bytes = vec![0xcc; input.len() * 8];
    assert_eq!(
        pack_float(
            view(&input, mono()),
            Encoding::Float64,
            Gain::new(1.0, false).unwrap(),
            1,
            &mut bytes
        ),
        Err(Error::Capacity)
    );
    assert!(bytes.iter().all(|x| *x == 0xcc));
    let mut chunk = PresentationChunk {
        pcm: view(&input, mono()),
        spec: StreamSpec {
            rate: 48000,
            layout: mono(),
            native: NativeSample::F64,
            organization: Organization::Interleaved,
            exact_presentation_total: None,
            trim_owner: TrimOwner::Symphonia,
            trim: TrimStatus::Unavailable,
            timebase: Rational::new(1, 48000).unwrap(),
            revision: 0,
        },
        identity: Identity::default(),
        presentation: FrameSpan {
            start: 0,
            frames: 65_537,
        },
    };
    assert_eq!(chunk.validate(), Err(Error::Capacity));
    chunk.presentation.frames = 1;
    assert!(chunk.validate().is_err());
}

#[test]
fn pool_publish_sanitizes_zero_channels_rejects_nonfinite_and_bad_integer_padding() {
    let layout = Conventional::FiveOneSide.layout();
    let mut pool =
        BlockPool::new(PoolPlan::new(layout, 48000, [Representation::F64; 8], 1).unwrap()).unwrap();
    let token = pool.checkout(Representation::F64).unwrap();
    if let StorageMut::F64(data) = pool.storage_mut(&token).unwrap() {
        data[..6].fill(0.25);
        data[0] = f64::NAN;
    } else {
        panic!();
    }
    let metadata = BlockMeta {
        active_channels: 3,
        ..meta(layout, 1)
    };
    assert_eq!(pool.publish(&token, metadata), Err(Error::NonFinite));
    if let StorageMut::F64(data) = pool.storage_mut(&token).unwrap() {
        data[0] = 0.5;
    } else {
        panic!();
    }
    pool.publish(&token, metadata).unwrap();
    let mut out = [1.0; 6];
    if let PreparedView::F64(pcm) = pool
        .prepared(&token, metadata.identity)
        .unwrap()
        .samples()
        .unwrap()
    {
        pcm.copy_interleaved(&mut out).unwrap();
    } else {
        panic!();
    }
    assert_eq!(out, [0.5, 0.25, 0.0, 0.0, 0.0, 0.0]);
    let mut pool = BlockPool::new(
        PoolPlan::new(
            stereo(),
            48000,
            [Representation::I32 { valid_bits: 24 }; 8],
            1,
        )
        .unwrap(),
    )
    .unwrap();
    let token = pool
        .checkout(Representation::I32 { valid_bits: 24 })
        .unwrap();
    if let StorageMut::I32(data) = pool.storage_mut(&token).unwrap() {
        data[0] = 1;
    } else {
        panic!();
    }
    assert_eq!(pool.publish(&token, meta(stereo(), 1)), Err(Error::Format));
}

#[test]
fn handoff_reserves_two_existing_slots_without_allocating_a_second_pool() {
    let reps = [
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F32,
        Representation::F64,
        Representation::F64,
    ];
    let mut pool = BlockPool::new(PoolPlan::new(stereo(), 48000, reps, 128).unwrap()).unwrap();
    let b = pool.reserve_handoff(Representation::F64, 256, 512).unwrap();
    assert_ne!(b[0], b[1]);
    assert_eq!(pool.checkout(Representation::F64), Err(Error::PoolFull));
    for _ in 0..6 {
        pool.checkout(Representation::F32).unwrap();
    }
    assert_eq!(pool.checkout(Representation::F32), Err(Error::PoolFull));
    pool.recycle(&b[0]).unwrap();
    pool.recycle(&b[1]).unwrap();
}

#[test]
fn repair_permuted_stereo_fold_tiers_and_coefficients_use_semantic_sets() {
    let reversed = Layout::new(&[Speaker::Fr, Speaker::Fl]).unwrap();
    let mut cases = 0;
    for conventional in Conventional::ALL {
        let source = conventional.layout();
        if source.same_set(mono()) || source.same_set(stereo()) {
            continue;
        }
        for lfe in [IncludeLfe::Off, IncludeLfe::On] {
            fn check<T: Sample>(source: Layout, reversed: Layout, lfe: IncludeLfe) {
                let canonical = Matrix::<T>::new(source, stereo(), lfe).unwrap();
                let permuted = Matrix::<T>::new(source, reversed, lfe).unwrap();
                assert_eq!(canonical.tier(), MappingTier::StereoFold);
                assert_eq!(permuted.tier(), MappingTier::StereoFold);
                for speaker in [Speaker::Fl, Speaker::Fr] {
                    for channel in 0..source.channels() {
                        let a = canonical
                            .coefficient(stereo().index(speaker).unwrap(), channel)
                            .unwrap()
                            .to_f64();
                        let b = permuted
                            .coefficient(reversed.index(speaker).unwrap(), channel)
                            .unwrap()
                            .to_f64();
                        assert_eq!(a, b);
                    }
                }
            }
            check::<f32>(source, reversed, lfe);
            check::<f64>(source, reversed, lfe);
            cases += 2;
        }
    }
    assert_eq!(cases, 52);
}

#[test]
fn repair_pool_tokens_fence_every_api_across_live_and_retired_instances() {
    fn make_pool() -> BlockPool {
        BlockPool::new(PoolPlan::new(stereo(), 48000, [Representation::F64; 8], 2).unwrap())
            .unwrap()
    }
    fn rejected_without_mutation(pool: &mut BlockPool, foreign: SlotToken, current: SlotToken) {
        let metadata = meta(stereo(), 2);
        let markers = [0.125, -0.375, 0.625, -0.875];
        assert_ne!(foreign, current);
        if let StorageMut::F64(pcm) = pool.storage_mut(&current).unwrap() {
            pcm[..4].copy_from_slice(&markers);
        } else {
            panic!();
        }
        assert!(matches!(pool.storage_mut(&foreign), Err(Error::StaleSlot)));
        assert_eq!(pool.publish(&foreign, metadata), Err(Error::StaleSlot));
        assert!(matches!(
            pool.prepared(&foreign, metadata.identity),
            Err(Error::StaleSlot)
        ));
        assert_eq!(pool.recycle(&foreign), Err(Error::StaleSlot));
        assert!(matches!(
            pool.prepared(&current, metadata.identity),
            Err(Error::Identity)
        ));
        if let StorageMut::F64(pcm) = pool.storage_mut(&current).unwrap() {
            assert_eq!(&pcm[..4], &markers);
        } else {
            panic!();
        }
        pool.publish(&current, metadata).unwrap();
        assert!(matches!(pool.storage_mut(&foreign), Err(Error::StaleSlot)));
        assert_eq!(pool.publish(&foreign, metadata), Err(Error::StaleSlot));
        assert!(matches!(
            pool.prepared(&foreign, metadata.identity),
            Err(Error::StaleSlot)
        ));
        assert_eq!(pool.recycle(&foreign), Err(Error::StaleSlot));
        let block = pool.prepared(&current, metadata.identity).unwrap();
        assert_eq!(block.metadata(), Some(&metadata));
        let mut got = [0.0; 4];
        if let PreparedView::F64(pcm) = block.samples().unwrap() {
            pcm.copy_interleaved(&mut got).unwrap();
        } else {
            panic!();
        }
        assert_eq!(got, markers);
        pool.recycle(&current).unwrap();
        assert!(matches!(pool.storage_mut(&current), Err(Error::StaleSlot)));
    }
    let mut original = make_pool();
    let retired = original.checkout(Representation::F64).unwrap();
    original.recycle(&retired).unwrap();
    drop(original);
    let mut replacement = make_pool();
    let current = replacement.checkout(Representation::F64).unwrap();
    // Exact reviewer control: retirement/reconstruction must not reset identity.
    assert_eq!(replacement.recycle(&retired), Err(Error::StaleSlot));
    rejected_without_mutation(&mut replacement, retired.clone(), current);
    let mut live = make_pool();
    let live_token = live.checkout(Representation::F64).unwrap();
    let mut other = make_pool();
    let other_token = other.checkout(Representation::F64).unwrap();
    rejected_without_mutation(&mut other, live_token.clone(), other_token);
    assert!(live.storage_mut(&live_token).is_ok());
    let mut moved = other;
    let moved_token = moved.checkout(Representation::F64).unwrap();
    assert!(moved.storage_mut(&moved_token).is_ok());
    moved.recycle(&moved_token).unwrap();
    let next_lease = moved.checkout(Representation::F64).unwrap();
    assert_ne!(moved_token, next_lease);
    assert!(matches!(
        moved.storage_mut(&moved_token),
        Err(Error::StaleSlot)
    ));
    assert!(moved.storage_mut(&next_lease).is_ok());
    for _ in 0..8 {
        let mut rebuilt = make_pool();
        let new_token = rebuilt.checkout(Representation::F64).unwrap();
        rejected_without_mutation(&mut rebuilt, retired.clone(), new_token);
    }
}
