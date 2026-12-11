//! Known small pixels and hostile framing; generated media only.
use super::*;
#[path = "artwork_mp4_prefix.rs"]
mod mp4_prefix;
fn bitmap() -> Vec<u8> {
    let mut b = vec![0; 62];
    b[..2].copy_from_slice(b"BM");
    b[2..6].copy_from_slice(&62u32.to_le_bytes());
    b[10..14].copy_from_slice(&54u32.to_le_bytes());
    b[14..18].copy_from_slice(&40u32.to_le_bytes());
    b[18..22].copy_from_slice(&2u32.to_le_bytes());
    b[22..26].copy_from_slice(&1u32.to_le_bytes());
    b[26..28].copy_from_slice(&1u16.to_le_bytes());
    b[28..30].copy_from_slice(&24u16.to_le_bytes());
    b[54..60].copy_from_slice(&[0, 0, 255, 255, 0, 0]);
    b
}
fn gif(offset: bool, interlace: bool) -> Vec<u8> {
    let mut b = b"GIF89a".to_vec();
    b.extend(if offset { [3, 0, 2, 0] } else { [1, 0, 1, 0] });
    b.extend([0x80, 0, 0, 255, 0, 0, 0, 0, 255]);
    b.extend([0x21, 0xf9, 4, 1, 0, 0, 1, 0]); // blue index1 is transparent.
    b.push(0x2c);
    b.extend(if offset { [1, 0, 1, 0] } else { [0, 0, 0, 0] });
    b.extend([
        1,
        0,
        1,
        0,
        if interlace { 64 } else { 0 },
        2,
        2,
        0x44,
        1,
        0,
        0x3b,
    ]);
    b
}
#[test]
fn bmp_and_static_gif_are_reachable_with_exact_pixels_in_opaque_carriers() {
    let sandbox = crate::test_support::Sandbox::new("artwork-static-formats");
    let cancel = AtomicBool::new(false);
    for name in CARRIERS.iter().copied().filter(|n| *n != "mp4") {
        for (i, art) in [bitmap(), gif(false, false)].into_iter().enumerate() {
            let path = sandbox.paths.root().join(format!("{name}-{i}.bin"));
            std::fs::write(&path, carrier(name, &[(3, art)])).unwrap();
            let result = Core::new().load(request(&path, 256), &cancel).unwrap();
            assert_eq!(
                image(&result).rgba(),
                if i == 0 {
                    vec![255, 0, 0, 255, 0, 0, 255, 255]
                } else {
                    vec![255, 0, 0, 255]
                },
                "{name}"
            );
        }
    }
    for interlace in [false, true] {
        let (w, h, p) = decode::thumbnail(&gif(true, interlace), 256, &cancel).unwrap();
        assert_eq!((w, h), (3, 2));
        assert_eq!(&p[16..20], &[255, 0, 0, 255]);
        assert_eq!(&p[..16], &[0; 16]);
        assert_eq!(&p[20..], &[0; 4]);
    }
}
#[test]
fn gif_second_frame_without_loop_and_incomplete_stream_are_refused() {
    let cancel = AtomicBool::new(false);
    let art = gif(false, false);
    let descriptor = art.iter().position(|b| *b == 0x2c).unwrap();
    let mut animated = art[..art.len() - 1].to_vec();
    animated.extend_from_slice(&art[descriptor..]);
    assert_eq!(
        decode::thumbnail(&animated, 256, &cancel),
        Err(LoadError::Terminal(Terminal::Unsupported))
    );
    for end in 0..art.len() {
        assert!(
            decode::thumbnail(&art[..end], 256, &cancel).is_err(),
            "truncated at{end}"
        );
    }
    let mut outside = gif(true, false);
    let at = outside.iter().position(|b| *b == 0x2c).unwrap();
    outside[at + 1] = 3;
    assert!(decode::thumbnail(&outside, 256, &cancel).is_err());
    let mut bomb = bitmap();
    bomb[18..22].copy_from_slice(&4097u32.to_le_bytes());
    assert_eq!(
        decode::thumbnail(&bomb, 256, &cancel),
        Err(LoadError::Terminal(Terminal::OverBudget))
    );
}

#[test]
fn gif_metadata_is_skipped_and_canvas_scratch_cap_precedes_decode() {
    let cancel = AtomicBool::new(false);
    let art = gif(false, false);
    let mut annotated = art[..19].to_vec();
    annotated.extend([0x21, 0xfe]);
    for _ in 0..16 {
        annotated.push(255);
        annotated.extend([0x7f; 255]);
    }
    annotated.push(0);
    annotated.extend_from_slice(&art[19..]);
    assert_eq!(
        decode::thumbnail(&annotated, 256, &cancel).unwrap(),
        decode::thumbnail(&art, 256, &cancel).unwrap()
    );
    let mut bomb = art;
    bomb[6..8].copy_from_slice(&3001u16.to_le_bytes());
    bomb[8..10].copy_from_slice(&1000u16.to_le_bytes());
    assert_eq!(
        decode::thumbnail(&bomb, 256, &cancel),
        Err(LoadError::Terminal(Terminal::OverBudget))
    );
}

fn interlaced_gif(shortened: bool) -> Vec<u8> {
    let mut b = b"GIF89a".to_vec();
    b.extend([2, 0, 4, 0, 0x80, 0, 0, 255, 0, 0, 0, 0, 255]);
    b.extend([0x2c, 0, 0, 0, 0, 2, 0, 4, 0, 64, 2]);
    // Pass order for four rows:0,2,1,3. Clear before every literal holds
    // code width at3, independently specifying the eight expected indices.
    let mut codes = Vec::new();
    for index in [0u8, 1, 0, 0, 1, 1, 1, 0] {
        codes.extend([4, index]);
    }
    codes.push(5);
    let mut packed = vec![0u8; (codes.len() * 3).div_ceil(8)];
    for (i, code) in codes.into_iter().enumerate() {
        for bit in 0..3 {
            packed[(i * 3 + bit) / 8] |= ((code >> bit) & 1) << ((i * 3 + bit) % 8);
        }
    }
    if shortened {
        packed.truncate(1);
    }
    b.push(packed.len() as u8);
    b.extend(packed);
    b.extend([0, 0x3b]);
    b
}
#[test]
fn gif_multi_pass_rows_and_short_lzw_with_complete_framing() {
    let cancel = AtomicBool::new(false);
    let valid = interlaced_gif(false);
    let (w, h, pixels) = decode::thumbnail(&valid, 256, &cancel).unwrap();
    assert_eq!((w, h), (2, 4));
    let expected: Vec<u8> = [0, 1, 1, 1, 0, 0, 1, 0]
        .into_iter()
        .flat_map(|i| {
            if i == 0 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        })
        .collect();
    assert_eq!(pixels, expected);
    let short = interlaced_gif(true);
    assert!(decode::preflight(&short, &cancel).is_ok());
    assert_eq!(
        decode::thumbnail(&short, 256, &cancel),
        Err(LoadError::Terminal(Terminal::Malformed))
    );
    let mut missing_end = gif(false, false);
    let n = missing_end.len();
    missing_end.splice(n - 5..n - 2, [1, 4]);
    assert!(decode::preflight(&missing_end, &cancel).is_ok());
    assert_eq!(
        decode::thumbnail(&missing_end, 256, &cancel),
        Err(LoadError::Terminal(Terminal::Malformed))
    );
    let sandbox = crate::test_support::Sandbox::new("gif-malformed-front-fallback");
    let path = sandbox.paths.root().join("generated.flac");
    std::fs::write(&path, flac(&[(3, missing_end), (4, valid)])).unwrap();
    let result = Core::new().load(request(&path, 256), &cancel).unwrap();
    assert_eq!(image(&result).rgba(), expected);
}
#[test]
fn gif_plain_text_does_not_transfer_graphics_control_transparency() {
    let art = gif(false, false);
    let descriptor = art.iter().position(|b| *b == 0x2c).unwrap();
    let mut plain = art[..descriptor].to_vec();
    plain.extend([0x21, 1, 12]);
    plain.extend([0; 12]);
    plain.push(0);
    plain.extend_from_slice(&art[descriptor..]);
    assert_eq!(
        decode::preflight(&plain, &AtomicBool::new(false)),
        Err(LoadError::Terminal(Terminal::Unsupported))
    );
}
#[test]
fn mp4_bmp_kind_and_signature_must_agree() {
    let sandbox = crate::test_support::Sandbox::new("artwork-covr-bmp");
    for (kind, expected) in [
        (27, None),
        (13, Some(Terminal::Malformed)),
        (14, Some(Terminal::Malformed)),
        (99, Some(Terminal::Unsupported)),
    ] {
        let mut data = (kind as u32).to_be_bytes().to_vec();
        data.extend([0; 4]);
        data.extend(bitmap());
        let list = atom(b"ilst", &atom(b"covr", &atom(b"data", &data)));
        let mut meta = vec![0; 4];
        meta.extend(list);
        let mut bytes = atom(b"ftyp", b"M4A \0\0\0\0");
        bytes.extend(atom(b"moov", &atom(b"udta", &atom(b"meta", &meta))));
        let path = sandbox.paths.root().join(format!("{kind}.m4a"));
        std::fs::write(&path, bytes).unwrap();
        let result = Core::new()
            .load(request(&path, 256), &AtomicBool::new(false))
            .unwrap();
        if let Some(t) = expected {
            terminal(&result, t)
        } else {
            assert_eq!(image(&result).rgba(), [255, 0, 0, 255, 0, 0, 255, 255]);
        }
    }
}
#[test]
fn presentation_epochs_reuse_pixels_but_artwork_generation_invalidates_tickets() {
    let sandbox = crate::test_support::Sandbox::new("artwork-independent-currency");
    let path = sandbox.paths.root().join("cover.flac");
    std::fs::write(&path, flac(&[(3, png(512, 512, [11, 22, 33, 255]))])).unwrap();
    let cancel = AtomicBool::new(false);
    let mut core = Core::presentations();
    let first = core.load(request(&path, 512), &cancel).unwrap();
    let ticket = core.issue_reuse(&first).unwrap();
    let mut next = request(&path, 512);
    next.stamp.demand_epoch += 1;
    next.stamp.content_revision += 1;
    let next_stamp = next.stamp;
    let source = next.source.clone();
    let second = core.load(next, &cancel).unwrap();
    assert!(Arc::ptr_eq(image(&first), image(&second)));
    assert_eq!(core.extractions(), 1);
    assert!(
        core.pin_reuse(&ticket, next_stamp, &source, 512, &cancel)
            .is_ok()
    );
    core.set_generation(1);
    assert!(matches!(
        core.pin_reuse(&ticket, next_stamp, &source, 512, &cancel),
        Err(LoadError::Stale)
    ));
    let third = core.load(request(&path, 512), &cancel).unwrap();
    assert!(!Arc::ptr_eq(image(&first), image(&third)));
    assert_eq!(core.extractions(), 2);
    let other = core.issue_reuse(&third).unwrap();
    assert_ne!(ticket.id(), other.id());
}
