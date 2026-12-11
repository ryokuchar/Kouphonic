//! GPL-3.0-only. Bounded recognition, not independent codec qualification.
use super::*;
use std::cell::Cell;

fn boxed(tag: &[u8; 4], size: usize, extended: bool) -> Vec<u8> {
    let mut b = vec![0; size];
    b[..4].copy_from_slice(&(if extended { 1 } else { size as u32 }).to_be_bytes());
    b[4..8].copy_from_slice(tag);
    if extended {
        b[8..16].copy_from_slice(&(size as u64).to_be_bytes());
    }
    b
}
fn parse(bytes: &[u8]) -> (Result<bool>, usize, usize) {
    let reads = Cell::new(0);
    let copied = Cell::new(0);
    let result = mp4_prefix(
        bytes.len() as u64,
        &bytes[..bytes.len().min(12)],
        |at, dst| {
            reads.set(reads.get() + 1);
            copied.set(copied.get() + dst.len());
            let at = at as usize;
            let src = bytes.get(at..at + dst.len()).ok_or_else(|| {
                failure(
                    transport::SourceFault::Malformed,
                    Cause::Malformed,
                    "Truncated test header",
                )
            })?;
            dst.copy_from_slice(src);
            Ok(())
        },
    );
    (result, reads.get(), copied.get())
}
#[test]
fn mp4_recognition_padding_and_extended_headers_preserve_content_route() {
    for prefix in [
        vec![],
        boxed(b"free", 8, false),
        boxed(b"free", 16, true),
        boxed(b"wide", 8, false),
        [boxed(b"free", 8, false), boxed(b"skip", 24, true)].concat(),
        [boxed(b"free", 8, false), boxed(b"uuid", 24, false)].concat(),
        boxed(b"skip", 8, false),
    ] {
        for extended in [false, true] {
            let mut bytes = prefix.clone();
            bytes.extend(boxed(b"ftyp", if extended { 24 } else { 16 }, extended));
            let (result, reads, copied) = parse(&bytes);
            assert!(result.unwrap());
            assert!(reads <= 4);
            assert!(copied <= 32);
        }
    }
    for tag in [b"moov", b"mdat"] {
        assert!(parse(&boxed(tag, 8, false)).0.unwrap());
    }
}
#[test]
fn mp4_recognition_leading_skip_extended_malformed_and_truncated_controls() {
    for prefix in [boxed(b"skip", 8, false), boxed(b"skip", 24, true)] {
        let bytes = [prefix, boxed(b"ftyp", 16, false)].concat();
        assert!(parse(&bytes).0.unwrap());
    }
    for declared in [2u64, 7, 15, u64::MAX] {
        let mut bytes = [boxed(b"skip", 16, true), boxed(b"ftyp", 16, false)].concat();
        bytes[8..16].copy_from_slice(&declared.to_be_bytes());
        assert_eq!(
            parse(&bytes).0.err().unwrap().fault,
            transport::SourceFault::Malformed
        );
    }
    for length in [8, 9, 12, 15] {
        let mut bytes = boxed(b"skip", 16, true);
        bytes.truncate(length);
        assert_eq!(
            parse(&bytes).0.err().unwrap().fault,
            transport::SourceFault::Malformed
        );
    }
}
#[test]
fn mp4_recognition_leading_skip_retains_prefix_budgets_and_opaque_payload() {
    let bytes = [
        boxed(b"skip", 8, false).repeat(MAX_MP4_PREFIX_BOXES),
        boxed(b"ftyp", 16, false),
    ]
    .concat();
    let (result, reads, copied) = parse(&bytes);
    assert_eq!(
        result.err().unwrap().fault,
        transport::SourceFault::ResourceLimit
    );
    assert_eq!((reads, copied), (63, 504));
    let bytes = [boxed(b"skip", 64 * 1024, false), boxed(b"ftyp", 16, false)].concat();
    let (result, reads, copied) = parse(&bytes);
    assert!(result.unwrap());
    assert_eq!((reads, copied), (1, 8));
    let mut bytes = boxed(b"skip", 64, false);
    bytes[16..32].copy_from_slice(&boxed(b"ftyp", 16, false));
    assert_eq!(
        parse(&bytes).0.err().unwrap().fault,
        transport::SourceFault::Unsupported
    );
}
#[test]
fn mp4_recognition_invalid_extents_and_ftyp_shapes_are_structural_errors() {
    let mut cases = Vec::new();
    for size in [0u64, 1, 7, 15, u64::MAX] {
        let mut b = boxed(b"free", 16, true);
        b[8..16].copy_from_slice(&size.to_be_bytes());
        cases.push(b);
    }
    let mut truncated = boxed(b"free", 16, true);
    truncated.truncate(12);
    cases.push(truncated);
    // 0xffffffff starts with a decisive MPEG sync signature. Keep that
    // precedence and use an unambiguous oversized BMFF extent here instead.
    for size in [2u32, 7, 17, 32, 0x7fff_ffff] {
        let mut b = boxed(b"ftyp", 16, false);
        b[..4].copy_from_slice(&size.to_be_bytes());
        cases.push(b);
    }
    let mut mpeg_conflict = boxed(b"ftyp", 16, false);
    mpeg_conflict[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    let (result, reads, copied) = parse(&mpeg_conflict);
    assert!(matches!(result, Ok(false)));
    assert_eq!((reads, copied), (0, 0));
    let mut b = boxed(b"free", 8, false);
    b.extend([0u8; 4]);
    cases.push(b);
    for bytes in cases {
        let e = parse(&bytes).0.err().unwrap();
        assert_eq!(e.fault, transport::SourceFault::Malformed);
        assert_eq!(e.diagnostic.cause, Cause::Malformed);
        assert!(e.diagnostic.os_code.is_none());
    }
}
#[test]
fn mp4_recognition_zero_size_and_non_anchor_never_trigger_signature_search() {
    let mut ftyp = boxed(b"ftyp", 16, false);
    ftyp[..4].fill(0);
    assert!(parse(&ftyp).0.unwrap());
    let mut padding = boxed(b"free", 24, false);
    padding[..4].fill(0);
    padding[16..20].copy_from_slice(b"ftyp");
    assert_eq!(
        parse(&padding).0.err().unwrap().fault,
        transport::SourceFault::Unsupported
    );
    let mut unknown = boxed(b"free", 8, false);
    unknown.extend(boxed(b"junk", 16, false));
    unknown[20..24].copy_from_slice(b"ftyp");
    assert_eq!(
        parse(&unknown).0.err().unwrap().fault,
        transport::SourceFault::Unsupported
    );
    assert!(!parse(&boxed(b"junk", 16, false)).0.unwrap());
}
#[test]
fn mp4_recognition_prefix_and_box_budgets_refuse_without_payload_reads() {
    let mut boxes = boxed(b"free", 8, false).repeat(MAX_MP4_PREFIX_BOXES);
    boxes.extend(boxed(b"ftyp", 16, false));
    let (result, reads, copied) = parse(&boxes);
    assert_eq!(
        result.err().unwrap().fault,
        transport::SourceFault::ResourceLimit
    );
    assert_eq!(reads, MAX_MP4_PREFIX_BOXES - 1);
    assert_eq!(copied, (MAX_MP4_PREFIX_BOXES - 1) * 8);
    for size in [64 * 1024 - 8, 64 * 1024, 64 * 1024 + 1, 1024 * 1024] {
        for extended in [false, true] {
            let mut large = boxed(b"free", size, extended);
            large.extend(boxed(b"ftyp", 16, false));
            let (result, reads, copied) = parse(&large);
            assert!(result.unwrap());
            assert_eq!((reads, copied), if extended { (2, 16) } else { (1, 8) });
        }
    }
}
#[test]
fn mp4_recognition_exact_extended_header_work_and_box_boundary() {
    let mut exact = boxed(b"skip", 16, true).repeat(MAX_MP4_PREFIX_BOXES - 1);
    exact.extend(boxed(b"ftyp", 24, true));
    let (result, reads, copied) = parse(&exact);
    assert!(result.unwrap());
    assert_eq!(reads, 127);
    assert_eq!(copied + 12, MAX_MP4_PREFIX_BYTES as usize);
    assert_eq!(copied + 12, 1028);
    let mut excess = boxed(b"skip", 16, true).repeat(MAX_MP4_PREFIX_BOXES);
    excess.extend(boxed(b"ftyp", 24, true));
    let (result, reads, copied) = parse(&excess);
    assert_eq!(
        result.unwrap_err().fault,
        transport::SourceFault::ResourceLimit
    );
    assert_eq!((reads, copied + 12), (127, 1028));
}
#[test]
fn mp4_recognition_overflow_is_checked_at_nonzero_offset() {
    let mut bytes = boxed(b"free", 8, false);
    let mut huge = boxed(b"free", 16, true);
    huge[8..16].copy_from_slice(&u64::MAX.to_be_bytes());
    bytes.extend(huge);
    let result = mp4_prefix(u64::MAX, &bytes[..12], |at, dst| {
        let start = at as usize;
        dst.copy_from_slice(&bytes[start..start + dst.len()]);
        Ok(())
    });
    assert_eq!(
        result.err().unwrap().fault,
        transport::SourceFault::Malformed
    );
}
#[test]
fn mp4_recognition_preserves_cancellation_and_original_os_error_per_read() {
    let mut bytes = boxed(b"free", 8, false);
    bytes.extend(boxed(b"skip", 16, true));
    bytes.extend(boxed(b"ftyp", 16, false));
    for stop in [1, 2, 3] {
        let count = Cell::new(0);
        let result = mp4_prefix(bytes.len() as u64, &bytes[..12], |at, dst| {
            let n = count.get() + 1;
            count.set(n);
            if n == stop {
                return Err(failure(
                    transport::SourceFault::Canceled,
                    Cause::Canceled,
                    "Canceled prefix read",
                ));
            }
            let at = at as usize;
            dst.copy_from_slice(&bytes[at..at + dst.len()]);
            Ok(())
        });
        assert_eq!(
            result.err().unwrap().fault,
            transport::SourceFault::Canceled
        );
        assert_eq!(count.get(), stop);
    }
    let result = mp4_prefix(bytes.len() as u64, &bytes[..12], |_, _| {
        Err(io_error(std::io::Error::from_raw_os_error(5)))
    });
    let error = result.err().unwrap();
    assert_eq!(error.fault, transport::SourceFault::ReadIo(5));
    assert_eq!(error.diagnostic.os_code, Some(5));
}

// Deterministic virtual U8 WAV: probe the actual accepted core without writing
// or allocating the 1.7+ GB presentation extent of a conflicting RIFF size.
struct VirtualWave {
    header: [u8; 44],
    length: u64,
}
impl decode::AdmittedSource for VirtualWave {
    fn identity(&self) -> decode::SourceIdentity {
        decode::SourceIdentity {
            object_key: b"precedence-virtual-wave".to_vec(),
            size: self.length,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.length
    }
    fn read_exact_at(
        &mut self,
        at: u64,
        dst: &mut [u8],
        cancel: &decode::Cancellation,
    ) -> std::io::Result<()> {
        cancel.check()?;
        assert!(
            at.checked_add(dst.len() as u64)
                .is_some_and(|end| end <= self.length)
        );
        assert!(dst.len() <= decode::MAX_READ_BYTES);
        dst.fill(128);
        for (i, v) in dst.iter_mut().enumerate() {
            let offset = at + i as u64;
            if offset < 44 {
                *v = self.header[offset as usize];
            }
        }
        Ok(())
    }
}
fn conflicting_wave(tag: &[u8; 4]) -> VirtualWave {
    let riff = u32::from_le_bytes(*tag);
    let data = riff - 36;
    assert_eq!(data % 2, 0);
    let mut h = [0; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(tag);
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&2u16.to_le_bytes());
    h[24..28].copy_from_slice(&48000u32.to_le_bytes());
    h[28..32].copy_from_slice(&96000u32.to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&8u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..].copy_from_slice(&data.to_le_bytes());
    VirtualWave {
        header: h,
        length: u64::from(riff) + 8,
    }
}
#[test]
fn precedence_virtual_riff_free_and_ftyp_reach_the_original_wave_probe() {
    for tag in [b"free", b"ftyp"] {
        let source = conflicting_wave(tag);
        let header = source.header;
        let length = source.length;
        let result = mp4_prefix(length, &header[..12], |_, _| {
            panic!("Decisive WAV must not read BMFF headers")
        });
        assert!(matches!(result, Ok(false)));
        let probe = decode::probe(Box::new(source), Default::default()).unwrap();
        assert_eq!(probe.stream.container, decode::Container::Wave);
        assert_eq!(probe.stream.declared_frames, Some((length - 44) / 2));
        println!(
            "DECISIVE_WAVE size_word={} length={length} frames={:?} bmff=false additional_reads=0",
            std::str::from_utf8(tag).unwrap(),
            probe.stream.declared_frames
        );
    }
}
#[test]
fn precedence_known_container_signatures_win_over_all_weak_bmff_tags() {
    for tag in [b"free", b"skip", b"wide", b"moov", b"mdat", b"ftyp"] {
        for (magic, form) in [
            (*b"RIFF", *b"WAVE"),
            (*b"RF64", *b"WAVE"),
            (*b"FORM", *b"AIFF"),
            (*b"FORM", *b"AIFC"),
            (*b"fLaC", [0; 4]),
            (*b"wvpk", [0; 4]),
            (*b"OggS", [0; 4]),
            (*b"ID3\x04", [0; 4]),
            ([0xff, 0xfb, 0x90, 0], [0; 4]),
            ([0xff, 0xf1, 0x50, 0x80], [0; 4]),
        ] {
            let mut h = [0; 12];
            h[..4].copy_from_slice(&magic);
            h[4..8].copy_from_slice(tag);
            h[8..].copy_from_slice(&form);
            assert!(matches!(
                mp4_prefix(u64::MAX, &h, |_, _| panic!("No speculative header reads")),
                Ok(false)
            ));
        }
    }
}
#[test]
fn precedence_malformed_positive_wave_keeps_its_own_structural_error() {
    let mut source = conflicting_wave(b"free");
    source.length = 44;
    assert!(matches!(
        mp4_prefix(source.length, &source.header[..12], |_, _| panic!(
            "No alternate container read"
        )),
        Ok(false)
    ));
    let error = match decode::probe(Box::new(source), Default::default()) {
        Err(e) => decode_error(e),
        Ok(_) => panic!("Truncated WAV admitted"),
    };
    assert_eq!(error.fault, transport::SourceFault::Malformed);
    assert_eq!(error.diagnostic.cause, Cause::Malformed);
    assert_eq!(error.diagnostic.os_code, None);
}
