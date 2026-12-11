//! Independent synthetic area/alpha/orientation controls. No personal artwork.
use super::*;
use image::{ExtendedColorType, ImageEncoder};

#[test]
fn area_filter_integrates_checkerboards_and_fractional_coverage() {
    let cancel = AtomicBool::new(false);
    let checker: Vec<u8> = (0..4)
        .flat_map(|y| {
            (0..4).flat_map(move |x| {
                [if (x + y) % 2 == 0 { 0 } else { 255 }; 3]
                    .into_iter()
                    .chain([255])
            })
        })
        .collect();
    assert_eq!(
        resample_rgba(4, 4, &checker, 2, &cancel).unwrap(),
        (2, 2, [128, 128, 128, 255].repeat(4))
    );
    // Each destination covers one black pixel and half the white pixel.
    assert_eq!(
        resample_rgba(
            3,
            1,
            &[0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255],
            2,
            &cancel
        )
        .unwrap(),
        (2, 1, [85, 85, 85, 255].repeat(2))
    );
}

#[test]
fn transparent_rgb_does_not_bleed_into_area_reductions() {
    let cancel = AtomicBool::new(false);
    assert_eq!(
        resample_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 255, 0], 1, &cancel).unwrap(),
        (1, 1, vec![255, 0, 0, 128])
    );
    assert_eq!(
        resample_rgba(2, 1, &[255, 0, 0, 0, 0, 0, 255, 0], 1, &cancel).unwrap(),
        (1, 1, vec![0; 4])
    );
    // Opacity weighting, rather than averaging straight RGB, gives 200 red.
    assert_eq!(
        resample_rgba(2, 1, &[240, 0, 0, 100, 0, 0, 0, 20], 1, &cancel).unwrap(),
        (1, 1, vec![200, 0, 0, 60])
    );
}

#[test]
fn no_upscale_preserves_exact_including_transparent_native_pixels() {
    let cancel = AtomicBool::new(false);
    let pixels = vec![9, 8, 7, 0, 1, 2, 3, 4];
    assert_eq!(
        resample_rgba(2, 1, &pixels, 256, &cancel).unwrap(),
        (2, 1, pixels)
    );
    for (w, h, edge, pixels) in [
        (0, 1, 1, vec![]),
        (1, 1, 0, vec![0; 4]),
        (1, 1, MAX_CARD_EDGE + 1, vec![0; 4]),
        (1, 1, 1, vec![0; 3]),
    ] {
        assert!(resample_rgba(w, h, &pixels, edge, &cancel).is_err());
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

#[test]
fn all_exif_orientations_are_applied_before_area_reduction() {
    let mut png = Vec::new();
    // Two solid 2x2 blocks reduce exactly to red then blue.
    let row = [
        255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255,
    ];
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&row.repeat(2), 4, 2, ExtendedColorType::Rgba8)
        .unwrap();
    let cancel = AtomicBool::new(false);
    for orientation in 1..=8u8 {
        let mut data = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        data.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
        let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
        chunk.extend(b"eXIf");
        chunk.extend(data);
        chunk.extend(crc32(&chunk[4..]).to_be_bytes());
        let mut image = png[..33].to_vec();
        image.extend(chunk);
        image.extend_from_slice(&png[33..]);
        let (w, h, pixels) = thumbnail(&image, 2, &cancel).unwrap();
        assert_eq!((w, h), if orientation >= 5 { (1, 2) } else { (2, 1) });
        assert_eq!(
            pixels,
            if matches!(orientation, 2 | 3 | 7 | 8) {
                vec![0, 0, 255, 255, 255, 0, 0, 255]
            } else {
                vec![255, 0, 0, 255, 0, 0, 255, 255]
            },
            "orientation {orientation}"
        );
    }
}

#[test]
fn area_filter_observes_cancellation_inside_large_source_boxes() {
    let cancel = AtomicBool::new(true);
    assert_eq!(
        resample_rgba(1, 1, &[0; 4], 1, &cancel),
        Err(LoadError::Canceled)
    );
    cancel.store(false, Ordering::Release);
    let calls = std::cell::Cell::new(0);
    let result = sample_area::<false>(2048, 2, 1, &cancel, |_, _| {
        calls.set(calls.get() + 1);
        if calls.get() == 32 {
            cancel.store(true, Ordering::Release);
        }
        [128; 4]
    });
    assert_eq!(result, Err(LoadError::Canceled));
    assert_eq!(
        calls.get(),
        2048,
        "next source row is a cancellation boundary"
    );
}

#[test]
fn opaque_rgb_matches_alpha_weighted_pixels_at_fractional_edges() {
    let cancel = AtomicBool::new(false);
    let pixel = |x, y| {
        [
            (x * 19 + y * 23) as u8,
            (x * 31 + y * 7) as u8,
            (x * y) as u8,
            255,
        ]
    };
    for (w, h) in [(31, 17), (17, 31), (31, 1), (1, 31)] {
        for edge in [1, 7, 16, 30, 31, 64] {
            assert_eq!(
                sample_area::<true>(w, h, edge, &cancel, pixel).unwrap(),
                sample_area::<false>(w, h, edge, &cancel, pixel).unwrap(),
                "{w}×{h} at edge {edge}",
            );
        }
    }
}
