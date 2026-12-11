//! Synthetic decoder allocation and exact-pixel controls; no device or music.
use super::*;
use image::{ExtendedColorType, ImageEncoder};

fn plain_png(w: u32, h: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            &[11, 22, 33, 44].repeat((w * h) as usize),
            w,
            h,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    png(&bytes, &AtomicBool::new(false)).unwrap().0.into_owned()
}

fn indexed_gif(w: u16, h: u16, pixels: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut bytes, w, h, &[255, 0, 0, 0, 0, 255]).unwrap();
        encoder
            .write_frame(&gif::Frame::from_indexed_pixels(w, h, pixels, Some(1)))
            .unwrap();
    }
    bytes
}

#[test]
fn sanitizers_borrow_clean_inputs_and_allocate_only_kept_metadata_bytes() {
    let cancel = AtomicBool::new(false);
    let plain = plain_png(2, 1);
    assert!(matches!(png(&plain, &cancel).unwrap().0, Cow::Borrowed(_)));
    let mut annotated = plain[..33].to_vec();
    annotated.extend(1_000_000u32.to_be_bytes());
    annotated.extend(b"tEXt");
    annotated.resize(annotated.len() + 1_000_000 + 4, 0);
    annotated.extend_from_slice(&plain[33..]);
    let safe = png(&annotated, &cancel).unwrap().0;
    assert_eq!(safe.as_ref(), plain);
    let Cow::Owned(safe) = safe else {
        panic!("metadata was not stripped")
    };
    assert_eq!(safe.capacity(), plain.len());
    #[cfg(windows)]
    {
        let (result, calls, bytes) =
            crate::performance_support::allocations(|| preflight(&annotated, &cancel));
        assert_eq!(result, Ok(()));
        assert_eq!((calls, bytes), (0, 0), "PNG preflight output allocation");
    }

    let plain = indexed_gif(2, 1, vec![0, 1]);
    assert!(matches!(
        static_gif(&plain, &cancel).unwrap(),
        Cow::Borrowed(_)
    ));
    let mut annotated = plain[..19].to_vec();
    annotated.extend([0x21, 0xfe]);
    for _ in 0..4096 {
        annotated.push(255);
        annotated.extend([42; 255]);
    }
    annotated.push(0);
    annotated.extend_from_slice(&plain[19..]);
    let safe = static_gif(&annotated, &cancel).unwrap();
    assert_eq!(safe.as_ref(), plain);
    let Cow::Owned(safe) = safe else {
        panic!("metadata was not stripped")
    };
    assert_eq!(safe.capacity(), plain.len());
    #[cfg(windows)]
    {
        let (result, calls, bytes) =
            crate::performance_support::allocations(|| preflight(&annotated, &cancel));
        assert_eq!(result, Ok(()));
        assert_eq!((calls, bytes), (0, 0), "GIF preflight output allocation");
    }
}

#[test]
fn gif_sampling_keeps_offsets_transparency_and_rejects_unsampled_bad_indices() {
    let cancel = AtomicBool::new(false);
    let plain = indexed_gif(4, 2, vec![0, 1, 1, 0, 1, 0, 0, 1]);
    let small = thumbnail(&plain, 2, &cancel).unwrap();
    assert_eq!((small.0, small.1), (2, 1));
    assert_eq!(small.2, [255, 0, 0, 128].repeat(2));

    // Keep a 1x1 frame offset in a 4x2 canvas. Sampling must use canvas
    // coordinates rather than resizing the isolated indexed frame.
    let mut offset = indexed_gif(1, 1, vec![0]);
    offset[6..10].copy_from_slice(&[4, 0, 2, 0]);
    let descriptor = offset.iter().position(|v| *v == 0x2c).unwrap();
    offset[descriptor + 1..descriptor + 5].copy_from_slice(&[2, 0, 0, 0]);
    assert_eq!(
        thumbnail(&offset, 2, &cancel).unwrap().2,
        [0, 0, 0, 0, 255, 0, 0, 64]
    );

    let malformed = indexed_gif(4, 1, vec![0, 2, 0, 0]);
    assert_eq!(
        thumbnail(&malformed, 1, &cancel),
        Err(LoadError::Terminal(Terminal::Malformed))
    );
}

#[cfg(windows)]
#[test]
fn gif_small_thumbnail_does_not_allocate_a_full_rgba_canvas() {
    let bytes = indexed_gif(1024, 1024, vec![0; 1024 * 1024]);
    let (result, calls, allocated) =
        crate::performance_support::allocations(|| thumbnail(&bytes, 64, &AtomicBool::new(false)));
    let (w, h, rgba) = result.unwrap();
    assert_eq!((w, h), (64, 64));
    assert_eq!(rgba, [255, 0, 0, 255].repeat(64 * 64));
    assert!(allocated > 1024 * 1024, "allocator witness is active");
    assert!(
        allocated < 2 * 1024 * 1024,
        "source-sized RGBA canvas: {allocated}"
    );
    println!(
        "GIF 1024x1024 -> 64x64: allocation calls={calls}, requested bytes={allocated}; output bytes={}",
        rgba.len()
    );
}

#[cfg(windows)]
#[test]
fn unchanged_rgba_thumbnail_reuses_decoder_output_allocation() {
    let bytes = plain_png(512, 512);
    let (result, calls, allocated) =
        crate::performance_support::allocations(|| thumbnail(&bytes, 512, &AtomicBool::new(false)));
    let (w, h, rgba) = result.unwrap();
    assert_eq!((w, h), (512, 512));
    assert_eq!(rgba, [11, 22, 33, 44].repeat(512 * 512));
    assert!(allocated >= 512 * 512 * 4, "allocator witness is active");
    assert!(
        allocated < 2 * 512 * 512 * 4,
        "duplicate thumbnail pixels: {allocated}"
    );
    println!(
        "PNG 512x512 unchanged: allocation calls={calls}, requested bytes={allocated}; output bytes={}",
        rgba.len()
    );
}
