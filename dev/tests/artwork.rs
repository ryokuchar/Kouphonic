//! Generated redistributable artwork carriers. No private music or audio device.
use super::*;
use image::{ExtendedColorType, ImageEncoder};
use std::{cell::Cell, path::Path};
#[path = "artwork_review_fixes.rs"]
mod review_fixes;
#[path = "thumbnail_pipeline.rs"]
mod thumbnail_pipeline;
#[path = "artwork_display_formats.rs"]
mod display_formats;
#[test]
fn transient_card_1024_keeps_job_until_copy_or_discard_without_retaining_two_pixel_buffers() {
    let sandbox = crate::test_support::Sandbox::new("transient-card-1024");
    let path = sandbox.paths.root().join("generated.flac");
    std::fs::write(&path, flac(&[(3, png(1200, 1200, [19, 41, 83, 255]))])).unwrap();
    let mut core = Core::presentations();
    let cancel = AtomicBool::new(false);
    let card_request = || {
        let mut request = request(&path, 1024);
        request.stamp.table_scope = 0;
        request
    };
    let result = core.load_card(card_request(), &cancel).unwrap();
    assert_eq!((image(&result).width(), image(&result).height()), (1024, 1024));
    assert_eq!(core.usage().jobs, JOB_BYTES, "original job remains charged with its decoded pixels");
    assert!(core.usage().retained < 65536, "decoded card pixels are not cached in retained storage");
    assert!(matches!(core.load_card(card_request(), &cancel), Err(LoadError::Busy)),
        "another decoder cannot reuse the still-owned job reservation");
    let ticket = core.issue_reuse(&result).unwrap();
    let copy = core.reserve_presentation(image(&result), 1024 * 1024 * 4 + 64).unwrap();
    assert!(core.usage().retained < 5 * 1024 * 1024);
    core.clear();
    assert_eq!(core.usage().jobs, JOB_BYTES);
    drop(result);
    assert_eq!(core.usage().jobs, 0);
    assert!(core.usage().retained >= 1024 * 1024 * 4, "renderer lease remains independently charged");
    drop(copy); drop(ticket);
    assert_eq!(core.usage().retained, 0);
    CANCEL_PHASE.with(|phase| phase.set(4));
    assert!(matches!(core.load_card(card_request(), &cancel), Err(LoadError::Canceled)));
    assert_eq!(core.usage().jobs, 0);
    assert_eq!(core.usage().retained, 0);
}
#[test]
fn artwork_card_resolution_preserves_aspect_and_smaller_original_pixels() {
    let cancel = AtomicBool::new(false);
    let rgba = [19, 41, 83, 255].repeat(1200 * 600);
    for edge in [128, 512, 1024] {
        let (w, h, pixels) = decode::resample_rgba(1200, 600, &rgba, edge, &cancel).unwrap();
        assert_eq!((w, h), (edge, edge / 2));
        assert_eq!(pixels.len(), w as usize * h as usize * 4);
        assert!(pixels.chunks_exact(4).all(|p| p == [19, 41, 83, 255]));
    }
    let original = [1, 2, 3, 4].repeat(8);
    let (w, h, pixels) = decode::resample_rgba(4, 2, &original, 1024, &cancel).unwrap();
    assert_eq!((w, h, pixels), (4, 2, original));
    assert!(matches!(decode::resample_rgba(1200, 600, &rgba, 1025, &cancel), Err(LoadError::InvalidRequest)));
}
#[cfg(windows)]
#[path = "artwork_extraction.rs"]
mod extraction;
thread_local! { static CANCEL_PHASE: Cell<u8> = const { Cell::new(0) }; }
thread_local! {
    static DECODE_EVENTS: Cell<[usize; 10]> = const { Cell::new([0; 10]) };
    static DECODE_HOLD: std::cell::RefCell<Option<Arc<DecodeHold>>> = const { std::cell::RefCell::new(None) };
}
struct DecodeHold {
    entered: std::sync::Barrier,
    release: std::sync::Barrier,
}
pub(super) fn cancel_at(cancel: &AtomicBool, phase: u8) {
    DECODE_EVENTS.with(|v| {
        let mut events = v.get();
        events[phase as usize] += 1;
        v.set(events);
    });
    if phase == 8 {
        DECODE_HOLD.with(|v| {
            if let Some(hold) = v.borrow().as_ref() {
                hold.entered.wait();
                hold.release.wait();
            }
        });
    }
    CANCEL_PHASE.with(|v| {
        if v.get() == phase {
            cancel.store(true, Ordering::Release);
            v.set(0);
        }
    });
}
fn png(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
    let mut b = Vec::new();
    let pixels = color.repeat((w * h) as usize);
    image::codecs::png::PngEncoder::new(&mut b)
        .write_image(&pixels, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    b
}
fn jpeg() -> Vec<u8> {
    let mut b = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut b, 100)
        .encode(&[128; 24], 4, 2, ExtendedColorType::Rgb8)
        .unwrap();
    b
}
fn picture(kind: u32, bytes: &[u8]) -> Vec<u8> {
    let mut b = kind.to_be_bytes().to_vec();
    let mime: &[u8] = if bytes.starts_with(b"\xff\xd8") {
        b"image/jpeg"
    } else {
        b"image/png"
    };
    b.extend((mime.len() as u32).to_be_bytes());
    b.extend(mime);
    b.extend([0; 4]);
    for n in [4u32, 2, 32, 0, bytes.len() as u32] {
        b.extend(n.to_be_bytes());
    }
    b.extend(bytes);
    b
}
fn flac(pictures: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut b = b"fLaC".to_vec();
    b.extend([if pictures.is_empty() { 128 } else { 0 }, 0, 0, 34]);
    b.extend([0; 34]);
    for (i, (kind, bytes)) in pictures.iter().enumerate() {
        let p = picture(*kind, bytes);
        b.push(if i + 1 == pictures.len() { 134 } else { 6 });
        b.extend(&(p.len() as u32).to_be_bytes()[1..]);
        b.extend(p);
    }
    b
}
fn syncsafe(n: usize) -> [u8; 4] {
    [
        (n >> 21) as u8 & 127,
        (n >> 14) as u8 & 127,
        (n >> 7) as u8 & 127,
        n as u8 & 127,
    ]
}
fn id3(version: u8, pictures: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut frames = Vec::new();
    for (kind, bytes) in pictures {
        let mut p = vec![0];
        if version == 2 {
            p.extend(if bytes.starts_with(b"\xff\xd8") {
                b"JPG"
            } else {
                b"PNG"
            });
        } else {
            p.extend(if bytes.starts_with(b"\xff\xd8") {
                b"image/jpeg\0".as_slice()
            } else {
                b"image/png\0"
            });
        }
        p.push(*kind as u8);
        p.push(0);
        p.extend(bytes);
        if version == 2 {
            frames.extend(b"PIC");
            frames.extend(&(p.len() as u32).to_be_bytes()[1..]);
        } else {
            frames.extend(b"APIC");
            frames.extend(if version == 4 {
                syncsafe(p.len())
            } else {
                (p.len() as u32).to_be_bytes()
            });
            frames.extend([0; 2]);
        }
        frames.extend(p);
    }
    let mut b = vec![b'I', b'D', b'3', version, 0, 0];
    b.extend(syncsafe(frames.len()));
    b.extend(frames);
    b
}
fn chunked(kind: &str, art: &[u8]) -> Vec<u8> {
    let big = kind == "aiff";
    let rf64 = kind == "rf64";
    let mut chunks = Vec::new();
    if rf64 {
        chunks.extend(b"ds64");
        chunks.extend(28u32.to_le_bytes());
        chunks.extend([0; 28]);
    }
    chunks.extend(b"ID3 ");
    chunks.extend(if big {
        (art.len() as u32).to_be_bytes()
    } else {
        (art.len() as u32).to_le_bytes()
    });
    chunks.extend(art);
    if art.len() % 2 == 1 {
        chunks.push(0);
    }
    let len = (chunks.len() + 4) as u32;
    if rf64 {
        chunks[8..16].copy_from_slice(&u64::from(len).to_le_bytes());
    }
    let mut b = if big {
        b"FORM".to_vec()
    } else if rf64 {
        b"RF64".to_vec()
    } else {
        b"RIFF".to_vec()
    };
    b.extend(if big {
        len.to_be_bytes()
    } else if rf64 {
        u32::MAX.to_le_bytes()
    } else {
        len.to_le_bytes()
    });
    b.extend(if big { b"AIFF" } else { b"WAVE" });
    b.extend(chunks);
    b
}
fn base64(b: &[u8]) -> Vec<u8> {
    let chars = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    for chunk in b.chunks(3) {
        let a = chunk[0];
        let c = *chunk.get(1).unwrap_or(&0);
        let d = *chunk.get(2).unwrap_or(&0);
        out.push(chars[(a >> 2) as usize]);
        out.push(chars[((a & 3) << 4 | c >> 4) as usize]);
        out.push(if chunk.len() > 1 {
            chars[((c & 15) << 2 | d >> 6) as usize]
        } else {
            b'='
        });
        out.push(if chunk.len() > 2 {
            chars[(d & 63) as usize]
        } else {
            b'='
        });
    }
    out
}
fn comments(pictures: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut b = 0u32.to_le_bytes().to_vec();
    b.extend((pictures.len() as u32).to_le_bytes());
    for (kind, art) in pictures {
        let mut s = b"METADATA_BLOCK_PICTURE=".to_vec();
        s.extend(base64(&picture(*kind, art)));
        b.extend((s.len() as u32).to_le_bytes());
        b.extend(s);
    }
    b
}
fn ogg(opus: bool, pictures: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let head = if opus {
        let mut v = b"OpusHead".to_vec();
        v.extend([1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        v
    } else {
        let mut v = b"\x01vorbis".to_vec();
        v.resize(30, 0);
        v
    };
    let mut tags = if opus {
        b"OpusTags".to_vec()
    } else {
        b"\x03vorbis".to_vec()
    };
    tags.extend(comments(pictures));
    if !opus {
        tags.push(1);
    }
    let mut b = Vec::new();
    let mut sequence = 0u32;
    for (pi, packet) in [head, tags].iter().enumerate() {
        let mut lacing = vec![255; packet.len() / 255];
        lacing.push((packet.len() % 255) as u8);
        let mut at = 0;
        for (page, lace) in lacing.chunks(255).enumerate() {
            let flags = if pi == 0 {
                2
            } else if page > 0 {
                1
            } else {
                0
            };
            let mut h = b"OggS".to_vec();
            h.extend([0, flags]);
            h.extend([0; 8]);
            h.extend(7u32.to_le_bytes());
            h.extend(sequence.to_le_bytes());
            h.extend([0; 4]);
            h.push(lace.len() as u8);
            h.extend(lace);
            let n: usize = lace.iter().map(|v| *v as usize).sum();
            h.extend(&packet[at..at + n]);
            at += n;
            let crc = carriers::crc(&h);
            h[22..26].copy_from_slice(&crc.to_le_bytes());
            b.extend(h);
            sequence += 1;
        }
    }
    b
}
fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    b.extend(kind);
    b.extend(body);
    b
}
fn mp4(pictures: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut covr = Vec::new();
    for (_, art) in pictures {
        let image_type = if art.starts_with(b"\xff\xd8") {
            13u32
        } else {
            14u32
        };
        let mut d = image_type.to_be_bytes().to_vec();
        d.extend([0; 4]);
        d.extend(art);
        covr.extend(atom(b"data", &d));
    }
    let list = atom(b"ilst", &atom(b"covr", &covr));
    let mut meta = vec![0; 4];
    meta.extend(list);
    let mut b = atom(b"ftyp", b"M4A \0\0\0\0");
    b.extend(atom(b"moov", &atom(b"udta", &atom(b"meta", &meta))));
    b
}
fn ape(pictures: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut items = Vec::new();
    for (kind, art) in pictures {
        let mut value = b"generated.png\0".to_vec();
        value.extend(art);
        items.extend((value.len() as u32).to_le_bytes());
        items.extend(2u32.to_le_bytes());
        items.extend(if *kind == 3 {
            b"Cover Art (Front)\0".as_slice()
        } else {
            b"Cover Art (Back)\0"
        });
        items.extend(value);
    }
    let mut b = b"wvpk".to_vec();
    b.resize(256, 0);
    b.extend(&items);
    b.extend(b"APETAGEX");
    b.extend(2000u32.to_le_bytes());
    b.extend(((items.len() + 32) as u32).to_le_bytes());
    b.extend((pictures.len() as u32).to_le_bytes());
    b.extend([0; 12]);
    b
}
const CARRIERS: &[&str] = &[
    "flac", "id3v2", "id3v3", "id3v4", "wav", "aiff", "rf64", "vorbis", "opus", "mp4", "ape",
];
fn carrier(name: &str, pictures: &[(u32, Vec<u8>)]) -> Vec<u8> {
    match name {
        "flac" => flac(pictures),
        "id3v2" => id3(2, pictures),
        "id3v3" => id3(3, pictures),
        "id3v4" => id3(4, pictures),
        "wav" | "aiff" | "rf64" => chunked(name, &id3(4, pictures)),
        "vorbis" => ogg(false, pictures),
        "opus" => ogg(true, pictures),
        "mp4" => mp4(pictures),
        "ape" => ape(pictures),
        _ => unreachable!(),
    }
}
fn stamp() -> DemandStamp {
    DemandStamp {
        track_id: crate::query::TrackId::new(1).unwrap(),
        library_revision: 1,
        content_revision: 2,
        table_scope: 3,
        demand_epoch: 4,
    }
}
fn request(path: &Path, edge: u32) -> Request {
    Request {
        stamp: stamp(),
        source: crate::import_source::identify(path).unwrap(),
        edge,
    }
}
fn image(result: &ResultImage) -> &Arc<Thumbnail> {
    if let Outcome::Image(v) = &result.outcome {
        v
    } else {
        panic!("expected pixels: {:?}", result.outcome)
    }
}
fn terminal(result: &ResultImage, expected: Terminal) {
    assert!(
        matches!(result.outcome,Outcome::Terminal(v) if v==expected),
        "{:?}",
        result.outcome
    );
}
#[test]
fn all_carriers_png_jpeg_actual_pixels_and_absence() {
    let sandbox = crate::test_support::Sandbox::new("artwork-carriers");
    let cancel = AtomicBool::new(false);
    let mut core = Core::new();
    for name in CARRIERS {
        for jpeg_image in [false, true] {
            let art = if jpeg_image {
                jpeg()
            } else {
                png(4, 2, [21, 42, 63, 84])
            };
            let path = sandbox
                .paths
                .root()
                .join(format!("cover-{name}-{jpeg_image}-音楽.bin"));
            std::fs::write(&path, carrier(name, &[(3, art)])).unwrap();
            let result = core.load(request(&path, 256), &cancel).unwrap();
            let v = image(&result);
            assert_eq!((v.width(), v.height()), (4, 2), "{name}");
            assert_eq!(
                v.rgba(),
                if jpeg_image {
                    [128, 128, 128, 255]
                } else {
                    [21, 42, 63, 84]
                }
                .repeat(8),
                "{name}"
            );
        }
        let path = sandbox.paths.root().join(format!("absent-{name}"));
        std::fs::write(&path, carrier(name, &[])).unwrap();
        terminal(
            &core.load(request(&path, 64), &cancel).unwrap(),
            Terminal::Absent,
        );
    }
    core.clear();
    assert_eq!(core.usage().jobs, 0);
    assert_eq!(core.usage().retained, 0);
}
#[test]
fn front_priority_first_stable_supported_and_multiple_covers() {
    let sandbox = crate::test_support::Sandbox::new("artwork-priority");
    let cancel = AtomicBool::new(false);
    for name in CARRIERS {
        let mut core = Core::new();
        let first = png(1, 1, [1, 2, 3, 255]);
        let front = png(1, 1, [4, 5, 6, 255]);
        let later = png(1, 1, [7, 8, 9, 255]);
        let path = sandbox.paths.root().join(name);
        std::fs::write(
            &path,
            carrier(name, &[(4, first.clone()), (3, front), (3, later)]),
        )
        .unwrap();
        let result = core.load(request(&path, 64), &cancel).unwrap();
        assert_eq!(
            image(&result).rgba(),
            if *name == "mp4" {
                &[1, 2, 3, 255]
            } else {
                &[4, 5, 6, 255]
            },
            "{name}"
        );
        core.clear();
        drop(result);
        std::fs::write(
            &path,
            carrier(name, &[(3, b"GIF89a".to_vec()), (4, first.clone())]),
        )
        .unwrap();
        assert_eq!(
            image(&core.load(request(&path, 64), &cancel).unwrap()).rgba(),
            &[1, 2, 3, 255],
            "{name}"
        );
    }
}
#[test]
fn unsupported_and_malformed_are_not_absence() {
    let sandbox = crate::test_support::Sandbox::new("artwork-terminals");
    let cancel = AtomicBool::new(false);
    assert_eq!(decode::preflight(b"RIFF\x04\0\0\0WEBP", &cancel), Err(LoadError::Terminal(Terminal::Unsupported)));
    for name in CARRIERS {
        let mut core = Core::new();
        let path = sandbox.paths.root().join(name);
        std::fs::write(&path, carrier(name, &[(3, b"GIF89a".to_vec())])).unwrap();
        terminal(
            &core.load(request(&path, 64), &cancel).unwrap(),
            Terminal::Malformed, // GIF is recognized now; this header is truncated.
        );
        let mut damaged = png(2, 1, [1, 2, 3, 4]);
        damaged.truncate(damaged.len() - 1);
        let bytes = carrier(name, &[(3, damaged)]);
        std::fs::write(&path, bytes).unwrap();
        terminal(
            &core.load(request(&path, 64), &cancel).unwrap(),
            Terminal::Malformed,
        );
    }
}
#[test]
fn aspect_fit_and_straight_alpha_exact_pixels() {
    let cancel = AtomicBool::new(false);
    let art = png(8, 4, [90, 80, 70, 0]);
    let (w, h, v) = decode::thumbnail(&art, 3, &cancel).unwrap();
    assert_eq!((w, h), (3, 1));
    // Area filtering averages premultiplied color: an entirely transparent
    // reduced footprint has zero color contribution. Native pixels stay exact.
    assert_eq!(v, [0, 0, 0, 0].repeat(3));
    assert_eq!(decode::thumbnail(&art, 8, &cancel).unwrap().2, [90,80,70,0].repeat(32));
}
#[test]
fn dimension_pixel_bombs_lengths_and_overflow_are_rejected() {
    let cancel = AtomicBool::new(false);
    for (w, h) in [(4097, 1), (3000, 3000), (u32::MAX, u32::MAX)] {
        let mut b = png(1, 1, [0; 4]);
        b[16..20].copy_from_slice(&w.to_be_bytes());
        b[20..24].copy_from_slice(&h.to_be_bytes());
        assert_eq!(
            decode::thumbnail(&b, 64, &cancel).unwrap_err(),
            LoadError::Terminal(Terminal::OverBudget)
        );
    }
    let mut b = png(1, 1, [0; 4]);
    b[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(
        decode::thumbnail(&b, 64, &cancel).unwrap_err(),
        LoadError::Terminal(Terminal::Malformed)
    );
    assert_eq!(
        decode::thumbnail(&vec![0; MAX_ENCODED_BYTES + 1], 64, &cancel).unwrap_err(),
        LoadError::Terminal(Terminal::OverBudget)
    );
}
#[test]
fn cancellation_at_read_decode_and_prepublication_releases_every_owner() {
    let sandbox = crate::test_support::Sandbox::new("artwork-cancel");
    let path = sandbox.paths.root().join("generated.flac");
    std::fs::write(&path, flac(&[(3, png(64, 32, [1, 2, 3, 4]))])).unwrap();
    for phase in 1..=4 {
        let mut core = Core::new();
        let cancel = AtomicBool::new(false);
        CANCEL_PHASE.with(|v| v.set(phase));
        assert!(
            matches!(
                core.load(request(&path, 64), &cancel),
                Err(LoadError::Canceled)
            ),
            "phase {phase}"
        );
        assert_eq!(core.usage().jobs, 0);
        assert_eq!(core.usage().retained, 0);
        // Return is a real read completion fence, so the source can be opened
        // for writes/deletion immediately; cancellation never detaches a read.
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        drop(file);
    }
}
#[test]
fn stale_stamp_source_replacement_removal_and_negative_cache() {
    let sandbox = crate::test_support::Sandbox::new("artwork-source");
    let path = sandbox.paths.root().join("generated.flac");
    let cancel = AtomicBool::new(false);
    let mut core = Core::new();
    std::fs::write(&path, flac(&[])).unwrap();
    let old_source = crate::import_source::identify(&path).unwrap();
    let result = core.load(request(&path, 64), &cancel).unwrap();
    terminal(&result, Terminal::Absent);
    let cached = core.load(request(&path, 64), &cancel).unwrap();
    terminal(&cached, Terminal::Absent);
    assert_eq!(core.extractions(), 1);
    assert_eq!(core.cache_hits(), 1);
    for changed in 0..6 {
        let mut next = stamp();
        match changed {
            0 => next.demand_epoch += 1,
            1 => next.table_scope += 1,
            2 => next.track_id = crate::query::TrackId::new(2).unwrap(),
            3 => next.library_revision += 1,
            4 => next.content_revision += 1,
            _ => (),
        };
        assert_eq!(result.is_current(next, &old_source), changed == 5);
    }
    std::fs::write(&path, flac(&[(3, png(1, 1, [1, 2, 3, 4]))])).unwrap();
    assert!(matches!(
        result.pin_current(stamp(), &old_source, &cancel),
        Err(LoadError::SourceUnavailable)
    ));
    let new_source = crate::import_source::identify(&path).unwrap();
    assert!(!result.is_current(stamp(), &new_source));
    let new = core.load(request(&path, 64), &cancel).unwrap();
    assert_eq!(image(&new).rgba(), &[1, 2, 3, 4]);
    std::fs::remove_file(&path).unwrap();
    let late = core
        .load(
            Request {
                stamp: stamp(),
                source: new_source.clone(),
                edge: 64,
            },
            &cancel,
        )
        .unwrap();
    // Even removal cannot cause repeated cache lookup to reopen/redecode. The
    // mandatory final publication pin refuses the cached result instead.
    assert!(matches!(
        late.pin_current(stamp(), &new_source, &cancel),
        Err(LoadError::SourceUnavailable)
    ));
    drop(late);
    drop((result, cached, new));
    core.clear();
    assert_eq!(core.usage().retained, 0);
}
#[test]
fn shared_pixels_lru_eviction_retiring_copies_and_aggregate_admission() {
    let sandbox = crate::test_support::Sandbox::new("artwork-owners");
    let path = sandbox.paths.root().join("generated.flac");
    let cancel = AtomicBool::new(false);
    let mut core = Core::new();
    std::fs::write(&path, flac(&[(3, png(256, 256, [1, 2, 3, 4]))])).unwrap();
    let a = core.load(request(&path, 256), &cancel).unwrap();
    let b = core.load(request(&path, 256), &cancel).unwrap();
    assert!(Arc::ptr_eq(image(&a), image(&b)));
    let mut copies = Vec::new();
    while let Some(lease) = image(&a).reserve_copy() {
        copies.push(lease);
    }
    assert!(core.usage().retained <= RETAINED_BYTES);
    assert!(copies.len() > 1);
    assert!(matches!(
        core.load(request(&path, 255), &cancel),
        Err(LoadError::Busy)
    ));
    // Failed admission cannot free these live owners by removing their hints.
    // Preserve the old edge so fresh demand still hits the same pixels.
    let before = core.extractions();
    let reused = core.load(request(&path, 256), &cancel).unwrap();
    assert!(Arc::ptr_eq(image(&a), image(&reused)));
    assert_eq!(core.extractions(), before);
    drop(reused);
    core.clear();
    assert!(core.usage().retained > 0);
    drop(b);
    drop(a);
    assert!(core.usage().retained > 0);
    drop(copies);
    assert_eq!(core.usage().retained, 0);
    assert_eq!(core.usage().jobs, 0);
    assert_eq!(core.usage().high_jobs, JOB_BYTES);
}
#[test]
fn repeated_viewport_cycles_settle_and_terminal_entries_are_bounded() {
    let sandbox = crate::test_support::Sandbox::new("artwork-cycles");
    let cancel = AtomicBool::new(false);
    let mut core = Core::new();
    for i in 0..180 {
        let path = sandbox.paths.root().join(format!("generated-{i}.flac"));
        std::fs::write(&path, flac(&[])).unwrap();
        let result = core.load(request(&path, 64), &cancel).unwrap();
        terminal(&result, Terminal::Absent);
        assert!(core.cache.len() <= MAX_CACHE_ENTRIES);
        assert!(core.usage().retained <= RETAINED_BYTES);
    }
    core.clear();
    assert_eq!(core.usage().retained, 0);
}
#[test]
fn invalid_progressive_script_is_malformed_and_external_link_is_unsupported() {
    let cancel = AtomicBool::new(false);
    let mut j = jpeg();
    let sof = j.windows(2).position(|v| v == [255, 192]).unwrap();
    j[sof + 1] = 194;
    assert_eq!(
        decode::thumbnail(&j, 64, &cancel).unwrap_err(),
        LoadError::Terminal(Terminal::Malformed)
    );
    let sandbox = crate::test_support::Sandbox::new("artwork-linked");
    let path = sandbox.paths.root().join("generated.mp3");
    let mut tag = id3(3, &[(3, b"https://invalid.example/cover".to_vec())]);
    let mime = tag.windows(10).position(|v| v == b"image/png\0").unwrap();
    tag.splice(mime..mime + 10, b"-->\0".iter().copied());
    let total = tag.len() - 10;
    tag[6..10].copy_from_slice(&syncsafe(total));
    let frame = tag.len() - 20;
    tag[14..18].copy_from_slice(&(frame as u32).to_be_bytes());
    std::fs::write(&path, tag).unwrap();
    terminal(
        &Core::new().load(request(&path, 64), &cancel).unwrap(),
        Terminal::Unsupported,
    );
}

#[test]
fn covers_larger_than_text_allowance_and_ogg_continuation_are_reachable() {
    let sandbox = crate::test_support::Sandbox::new("artwork-large");
    let cancel = AtomicBool::new(false);
    let mut pixels = Vec::with_capacity(256 * 256 * 4);
    let mut n = 123456789u32;
    for _ in 0..256 * 256 * 4 {
        n ^= n << 13;
        n ^= n >> 17;
        n ^= n << 5;
        pixels.push(n as u8);
    }
    let mut art = Vec::new();
    image::codecs::png::PngEncoder::new(&mut art)
        .write_image(&pixels, 256, 256, ExtendedColorType::Rgba8)
        .unwrap();
    assert!(art.len() > crate::metadata::MAX_METADATA_BYTES);
    for name in CARRIERS {
        let path = sandbox.paths.root().join(name);
        std::fs::write(&path, carrier(name, &[(3, art.clone())])).unwrap();
        let mut core = Core::new();
        let result = core.load(request(&path, 256), &cancel).unwrap();
        assert_eq!(image(&result).rgba(), pixels, "{name}");
        assert!(core.usage().high_jobs <= JOB_BYTES);
        drop(result);
        core.clear();
        assert_eq!(core.usage().retained, 0);
    }
}
fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut b = (data.len() as u32).to_be_bytes().to_vec();
    b.extend(kind);
    b.extend(data);
    let mut crc = !0u32;
    for byte in &b[4..] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb88320
            } else {
                crc >> 1
            };
        }
    }
    b.extend((!crc).to_be_bytes());
    b
}
fn with_png_chunk(mut art: Vec<u8>, kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    art.splice(33..33, png_chunk(kind, data));
    art
}
#[test]
fn exif_orientations_are_applied_without_full_image_rotation_copies() {
    let cancel = AtomicBool::new(false);
    let mut art = Vec::new();
    image::codecs::png::PngEncoder::new(&mut art)
        .write_image(
            &[255, 0, 0, 255, 0, 0, 255, 255],
            2,
            1,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    for orientation in 1..=8u8 {
        let mut exif = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        exif.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
        let b = with_png_chunk(art.clone(), b"eXIf", &exif);
        let (w, h, p) = decode::thumbnail(&b, 64, &cancel).unwrap();
        assert_eq!((w, h), if orientation >= 5 { (1, 2) } else { (2, 1) });
        let reversed = matches!(orientation, 2 | 3 | 7 | 8);
        assert_eq!(
            p,
            if reversed {
                vec![0, 0, 255, 255, 255, 0, 0, 255]
            } else {
                vec![255, 0, 0, 255, 0, 0, 255, 255]
            },
            "orientation {orientation}"
        );
    }
}
#[test]
fn png_ancillary_animation_high_depth_and_decoder_corruption_policy() {
    let cancel = AtomicBool::new(false);
    let art = png(1, 1, [12, 34, 56, 78]);
    let b = with_png_chunk(
        art.clone(),
        b"zTXt",
        b"Ignored\0\0deliberately uninflated ancillary payload",
    );
    assert_eq!(
        decode::thumbnail(&b, 64, &cancel).unwrap().2,
        vec![12, 34, 56, 78]
    );
    let b = with_png_chunk(art.clone(), b"acTL", &[0, 0, 0, 1, 0, 0, 0, 0]);
    assert_eq!(
        decode::thumbnail(&b, 64, &cancel).unwrap_err(),
        LoadError::Terminal(Terminal::Unsupported)
    );
    let mut high = art.clone();
    high[24] = 16;
    assert_eq!(
        decode::thumbnail(&high, 64, &cancel).unwrap_err(),
        LoadError::Terminal(Terminal::Unsupported)
    );
    let mut bad = art;
    bad[29] ^= 1; // IHDR checksum, checked by the real PNG decoder.
    assert_eq!(
        decode::thumbnail(&bad, 64, &cancel).unwrap_err(),
        LoadError::Terminal(Terminal::Malformed)
    );
}
#[test]
fn malformed_carrier_extents_counts_base64_and_ogg_crc_are_bounded() {
    let sandbox = crate::test_support::Sandbox::new("artwork-malformed");
    let cancel = AtomicBool::new(false);
    let art = png(1, 1, [1, 2, 3, 4]);
    let mut cases = Vec::new();
    let mut f = flac(&[(3, art.clone())]);
    f[43..46].fill(255);
    cases.push((f, Terminal::Malformed));
    let mut t = id3(4, &[(3, art.clone())]);
    t[14] = 128;
    cases.push((t, Terminal::Malformed));
    let mut o = ogg(false, &[(3, art.clone())]);
    o[22] ^= 1;
    cases.push((o, Terminal::Malformed));
    let mut m = mp4(&[(3, art.clone())]);
    // An invalid MP4 extent without a conflicting coarse MPEG sync signature.
    m[..4].copy_from_slice(&0x7fff_ffffu32.to_be_bytes());
    cases.push((m, Terminal::Malformed));
    let mut a = ape(&[(3, art)]);
    let at = a.len() - 16;
    a[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    cases.push((a, Terminal::OverBudget));
    for (i, (bytes, expected)) in cases.iter().enumerate() {
        let path = sandbox.paths.root().join(format!("case-{i}"));
        std::fs::write(&path, bytes).unwrap();
        let mut core = Core::new();
        terminal(&core.load(request(&path, 64), &cancel).unwrap(), *expected);
        core.clear();
        assert_eq!(core.usage().retained, 0);
    }
    assert_eq!(
        carriers::base64(b"AB==", &AtomicBool::new(false)).unwrap_err(),
        LoadError::Terminal(Terminal::Malformed)
    );
}
#[test]
fn supported_picture_after_unqualified_front_profile_is_selected() {
    let sandbox = crate::test_support::Sandbox::new("artwork-profile-fallback");
    let path = sandbox.paths.root().join("generated.flac");
    let cancel = AtomicBool::new(false);
    let mut progressive = jpeg();
    let at = progressive
        .windows(2)
        .position(|v| v == [255, 192])
        .unwrap();
    progressive[at + 1] = 194;
    std::fs::write(
        &path,
        flac(&[(3, progressive), (4, png(1, 1, [7, 6, 5, 4]))]),
    )
    .unwrap();
    assert_eq!(
        image(&Core::new().load(request(&path, 64), &cancel).unwrap()).rgba(),
        &[7, 6, 5, 4]
    );
}
#[test]
fn maximum_admitted_pixel_count_decodes_with_charged_output() {
    let cancel = AtomicBool::new(false);
    let art = png(2000, 2000, [11, 22, 33, 44]);
    let (w, h, p) = decode::thumbnail(&art, 256, &cancel).unwrap();
    assert_eq!((w, h), (256, 256));
    assert_eq!(p, [11, 22, 33, 44].repeat(256 * 256));
}

#[test]
fn encoded_over_budget_is_terminal_cached_and_reservations_release() {
    let sandbox = crate::test_support::Sandbox::new("artwork-encoded-cap");
    let path = sandbox.paths.root().join("generated.flac");
    let cancel = AtomicBool::new(false);
    let mut core = Core::new();
    std::fs::write(&path, flac(&[(3, vec![0; MAX_ENCODED_BYTES + 1])])).unwrap();
    let a = core.load(request(&path, 64), &cancel).unwrap();
    terminal(&a, Terminal::OverBudget);
    let b = core.load(request(&path, 64), &cancel).unwrap();
    terminal(&b, Terminal::OverBudget);
    assert_eq!(core.extractions(), 1);
    assert_eq!(core.cache_hits(), 1);
    assert_eq!(core.usage().jobs, 0);
    core.clear();
    assert!(core.usage().retained > 0);
    drop((a, b));
    assert_eq!(core.usage().retained, 0);
}
#[test]
fn grayscale_png_and_jpeg_decode_to_opaque_rgba() {
    let cancel = AtomicBool::new(false);
    let mut p = Vec::new();
    image::codecs::png::PngEncoder::new(&mut p)
        .write_image(&[128; 8], 4, 2, ExtendedColorType::L8)
        .unwrap();
    assert_eq!(
        decode::thumbnail(&p, 64, &cancel).unwrap().2,
        [128, 128, 128, 255].repeat(8)
    );
    let mut j = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut j, 100)
        .encode(&[128; 8], 4, 2, ExtendedColorType::L8)
        .unwrap();
    assert_eq!(
        decode::thumbnail(&j, 64, &cancel).unwrap().2,
        [128, 128, 128, 255].repeat(8)
    );
}

#[test]
fn publication_pin_holds_the_verified_source_until_commit_or_discard() {
    let sandbox = crate::test_support::Sandbox::new("artwork-publication-pin");
    let path = sandbox.paths.root().join("generated.flac");
    let cancel = AtomicBool::new(false);
    std::fs::write(&path, flac(&[(3, png(1, 1, [1, 2, 3, 4]))])).unwrap();
    let source = crate::import_source::identify(&path).unwrap();
    let mut core = Core::new();
    let result = core.load(request(&path, 64), &cancel).unwrap();
    let mut next = stamp();
    next.demand_epoch += 1;
    assert!(matches!(
        result.pin_current(next, &source, &cancel),
        Err(LoadError::Stale)
    ));
    let pin = result.pin_current(stamp(), &source, &cancel).unwrap();
    #[cfg(windows)]
    {
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(std::fs::remove_file(&path).is_err());
    }
    drop(pin);
    std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    cancel.store(true, Ordering::Release);
    assert!(matches!(
        result.pin_current(stamp(), &source, &cancel),
        Err(LoadError::Canceled)
    ));
    drop(result);
    core.clear();
    assert_eq!(core.usage().retained, 0);
}

#[path = "artwork_pool_core.rs"]
mod pool_core;
