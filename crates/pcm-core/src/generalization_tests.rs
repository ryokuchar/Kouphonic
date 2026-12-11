use crate::*;

#[test]
fn p_generalization_known_roles_exact_order_zero_insertion_and_undefined_fold() {
    let full = Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap();
    assert_eq!(full.channels(), 18);
    let mut reverse = full.speakers().to_vec();
    reverse.reverse();
    let reordered = Layout::with_mask(&reverse, KNOWN_SPEAKER_MASK).unwrap();
    let matrix = Matrix::<f64>::new(full, reordered, IncludeLfe::Off).unwrap();
    let input: Vec<f64> = (0..18).map(|i| i as f64 + 0.5).collect();
    let mut out = vec![0.0; 18];
    matrix
        .apply(
            PcmView::new(Samples::Interleaved(&input), 1, full).unwrap(),
            &mut out,
        )
        .unwrap();
    assert_eq!(out, input.iter().copied().rev().collect::<Vec<_>>());
    assert_eq!(matrix.active_channels(), KNOWN_SPEAKER_MASK);
    let top = Layout::new(&[Speaker::Tbr]).unwrap();
    let placement = Matrix::<f32>::new(top, full, IncludeLfe::Off).unwrap();
    assert_eq!(placement.active_channels(), 1 << 17);
    assert_eq!(placement.eq_channels(), 1 << 17);
    let mut out = [-1.0f32; 18];
    placement
        .apply(
            PcmView::new(Samples::Interleaved(&[0.25]), 1, top).unwrap(),
            &mut out,
        )
        .unwrap();
    assert_eq!(out[17], 0.25);
    assert!(out[..17].iter().all(|x| *x == 0.0));
    assert!(Matrix::<f64>::new(top, Conventional::Stereo.layout(), IncludeLfe::Off).is_err());
    assert!(Layout::from_mask(1 << 18).is_err());
    assert!(Layout::new(&[Speaker::Tbr, Speaker::Tbr]).is_err());
}

#[test]
fn p_generalization_capacity_equations_match_actual_allocated_payloads() {
    for (rate, channels, q, expected) in [
        (48000, 2, 240, 65280),
        (192000, 8, 512, 557056),
        (48000, 18, 240, 587520),
        (8000, 1, 40, 5440),
    ] {
        let layout = match channels {
            1 => Conventional::Mono.layout(),
            2 => Conventional::Stereo.layout(),
            8 => Conventional::SevenOne.layout(),
            _ => Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap(),
        };
        let rep = Representation::F64;
        let plan = SoftwarePcmLayout::new(rate, layout, q, q, [rep; 8], rep, [rep; 8]).unwrap();
        assert_eq!(plan.total_bytes(), expected);
        assert_eq!(plan.frame_charge(), 17 * q);
        let movable = BlockPool::new(PoolPlan::new(layout, rate, [rep; 8], q).unwrap()).unwrap();
        let publication =
            BlockPool::new(PoolPlan::new(layout, rate, [rep; 8], q).unwrap()).unwrap();
        let aggregate = vec![0.0f64; q * channels].into_boxed_slice();
        assert!(movable.allocated_payload_bytes() <= plan.movable_bytes());
        assert!(publication.allocated_payload_bytes() <= plan.publication_bytes());
        assert!(std::mem::size_of_val(&*aggregate) <= plan.aggregate_bytes());
        assert_eq!(movable.plan().charged_bytes(), plan.movable_bytes());
        assert_eq!(publication.plan().charged_bytes(), plan.publication_bytes());
    }
}

#[test]
fn p_generalization_staging_exact_edges_and_precise_limit_reasons() {
    let layout = Conventional::Stereo.layout();
    let rep = Representation::F64;
    let edge = NativeStagingLayout::new(65536, layout, Encoding::Float32, rep).unwrap();
    assert_eq!(edge.native_bytes(), 524288);
    assert_eq!(edge.prepared_bytes(), 1048576);
    assert_eq!(
        NativeStagingLayout::new(65537, layout, Encoding::Float32, rep),
        Err(CapacityError::Limit {
            category: CapacityCategory::NativeStaging,
            required: 524352,
            allowed: 524288
        })
    );
    let all = Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap();
    assert_eq!(
        NativeStagingLayout::new(9600, all, Encoding::Float32, rep),
        Err(CapacityError::Limit {
            category: CapacityCategory::NativeStaging,
            required: 691200,
            allowed: 524288
        })
    );
    assert_eq!(
        NativeStagingLayout::new(usize::MAX, all, Encoding::Float64, rep),
        Err(CapacityError::ArithmeticOverflow)
    );
    let tiny =
        NativeStagingLayout::new(1, Conventional::Mono.layout(), Encoding::Pcm16, rep).unwrap();
    assert_eq!(tiny.native_bytes(), 64);
}

#[test]
fn p_generalization_high_channel_pack_masks_validate_and_zero_inserted_bytes() {
    let full = Layout::from_mask(KNOWN_SPEAKER_MASK).unwrap();
    let input = [0.5f32; 18];
    let mut out = [0u8; 72];
    pack_float(
        PcmView::new(Samples::Interleaved(&input), 1, full).unwrap(),
        Encoding::Float32,
        Gain::new(1.0, false).unwrap(),
        1 << 17,
        &mut out,
    )
    .unwrap();
    assert!(out[..68].iter().all(|b| *b == 0));
    assert_eq!(f32::from_le_bytes(out[68..72].try_into().unwrap()), 0.5);
    assert_eq!(
        pack_float(
            PcmView::new(Samples::Interleaved(&input), 1, full).unwrap(),
            Encoding::Float32,
            Gain::new(1.0, false).unwrap(),
            1 << 18,
            &mut out
        ),
        Err(Error::Layout)
    );
}
