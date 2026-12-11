// GPL-3.0-only. Bounded original Vorbis header allocation controls.
use super::*;
use std::io::Read as _;

fn comment(n: usize) -> Vec<u8> {
    let mut bytes = b"\x03vorbis".to_vec();
    bytes.extend(((n - 16) as u32).to_le_bytes());
    bytes.resize(n - 5, b'x');
    bytes.extend(0u32.to_le_bytes());
    bytes.push(1);
    assert_eq!(bytes.len(), n);
    bytes
}
fn comment_pages(n: usize, segments_per_page: usize) -> Vec<Vec<u8>> {
    let h = headers();
    let mut pages = prefix(&h[..1]);
    let bytes = comment(n);
    let mut at = 0;
    for (index, chunk) in laces(n).chunks(segments_per_page).enumerate() {
        let count = chunk.iter().map(|&n| usize::from(n)).sum::<usize>();
        pages.push(page(
            pages.len() as u32,
            if index == 0 { 0 } else { 1 },
            0,
            chunk,
            &bytes[at..at + count],
        ));
        at += count;
    }
    pages
}

#[test]
fn maximum_comment_requests_no_backing_beyond_header_limit() {
    // Full-page and deliberately fragmented acquisition, including an exact
    // multiple of 255 whose next page starts with the zero terminator.
    let mut cases = 0;
    for n in [65_025, HEADER_PACKET] {
        for segments in [1, 17, 255] {
            let pages = comment_pages(n, segments);
            let mut s = stream(pages.concat());
            let mut peak = 0;
            for expected in &pages {
                assert!(s.next().unwrap());
                assert_eq!(&s.buf, expected);
                assert!(s.packet.capacity() >= s.packet.len());
                peak = peak.max(s.packet.capacity());
                assert!(
                    peak <= HEADER_PACKET,
                    "n={n} segments={segments} peak={peak}"
                );
            }
            assert_eq!(s.headers, 2);
            assert_eq!(s.packet_len, 0);
            assert_eq!(s.packet.len(), 0);
            assert_eq!(s.appended_packet_bytes, 30 + n);
            println!("OGG_HEADER n={n} segments_per_page={segments} peak_capacity={peak}");
            cases += 1;
        }
    }
    assert_eq!(cases, 6);
}

#[test]
fn over_limit_header_fails_sticky_without_publishing_failed_page() {
    let pages = comment_pages(HEADER_PACKET + 1, 255);
    let mut s = stream(pages.concat());
    let mut output = vec![0xa5; 70_000];
    for expected in &pages[..pages.len() - 1] {
        let mut at = 0;
        while at < expected.len() {
            let n = s.read(&mut output).unwrap();
            assert!(n > 0 && n <= MAX_READ_BYTES);
            assert_eq!(&output[..n], &expected[at..at + n]);
            at += n;
        }
    }
    output.fill(0xa5);
    assert!(s.read(&mut output).is_err());
    assert_eq!(output, vec![0xa5; 70_000]);
    let bytes = s.access.meter.lock().unwrap().bytes;
    assert!(matches!(
        s.access.meter.lock().unwrap().fault,
        Some(Error::Limit("Ogg packet bytes"))
    ));
    assert!(s.packet.capacity() <= HEADER_PACKET);
    assert!(s.read(&mut output).is_err());
    assert_eq!(s.access.meter.lock().unwrap().bytes, bytes);
    assert_eq!(output, vec![0xa5; 70_000]);
}

#[test]
fn corrupt_maximum_comment_keeps_crc_precedence_and_no_header_append() {
    let mut pages = comment_pages(HEADER_PACKET, 255);
    let last = pages.last_mut().unwrap();
    *last.last_mut().unwrap() ^= 1;
    let mut s = stream(pages.concat());
    assert!(s.next().unwrap());
    assert!(s.next().unwrap());
    let appended = s.appended_packet_bytes;
    assert!(matches!(s.next(), Err(Error::Invalid("Ogg page CRC"))));
    assert_eq!(s.appended_packet_bytes, appended);
}

#[test]
fn maximum_comment_preserves_independent_pcm_seek_suffixes_and_eof() {
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../dev/artifacts/decoder-symphonia-expansion-20261018-r1/fixtures-r2");
    let original = std::fs::read(fixture.join("vorbis-stereo.ogg")).unwrap();
    let oracle = std::fs::read(fixture.join("vorbis-stereo.f32"))
        .unwrap()
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()) as f64)
        .collect::<Vec<_>>();
    assert_eq!(oracle.len(), 32_768 * 2);
    let h = headers();
    let mut pages = comment_pages(HEADER_PACKET, 255);
    pages.push(page(pages.len() as u32, 0, 0, &laces(h[2].len()), &h[2]));
    let mut at = 0;
    let mut header_packets = 0;
    while at < original.len() {
        let ls = &original[at + 27..at + 27 + usize::from(original[at + 26])];
        let payload = at + 27 + ls.len();
        let end = payload + ls.iter().map(|&n| usize::from(n)).sum::<usize>();
        if header_packets < 3 {
            header_packets += ls.iter().filter(|&&n| n < 255).count();
            assert!(header_packets <= 3);
        } else {
            pages.push(page(
                pages.len() as u32,
                original[at + 5],
                u64::from_le_bytes(original[at + 6..at + 14].try_into().unwrap()),
                ls,
                &original[payload..end],
            ));
        }
        at = end;
    }
    let mut d = Decoder::open(
        Box::new(Bytes(pages.concat())),
        Cancellation::default(),
        Segment {
            source_generation: 1,
            decode_generation: 1,
            track_segment: 1,
            handoff_ticket: None,
        },
    )
    .unwrap();
    let mut output = vec![0.; 257 * 2];
    let mut maximum = 0f64;
    let mut compared = 0;
    for (index, target) in [0, 0, 1, 1153, 32_767, 32_768].into_iter().enumerate() {
        if index != 0 {
            let old = d.segment();
            let receipt = d.seek(old, target, old.decode_generation + 1).unwrap();
            assert_eq!(receipt.requested_frame, target);
        }
        let mut frame = target as usize;
        loop {
            match d
                .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut output))
                .unwrap()
            {
                Read::Chunk(c) => {
                    assert_eq!(c.start_frame, frame as u64);
                    for (actual, expected) in output[..c.frames * 2]
                        .iter()
                        .zip(&oracle[frame * 2..(frame + c.frames) * 2])
                    {
                        maximum = maximum.max((actual - expected).abs());
                        assert!((actual - expected).abs() <= 4e-5);
                        compared += 1;
                    }
                    frame += c.frames;
                }
                Read::End(e) => {
                    assert_eq!(frame, 32_768);
                    assert_eq!(e.observed_frames, 32_768);
                    break;
                }
            }
        }
    }
    assert!(compared > oracle.len());
    println!(
        "OGG_MAX_HEADER independent_samples_compared={compared} full_and_seek_eof_legs=6 max_absolute={maximum}"
    );
}
