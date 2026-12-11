// GPL-3.0-only. Strict framing controls using original retained CC0 headers.
use super::*;
#[path = "decoder_ogg_empty_pages_20261102.rs"]
mod empty_pages;

#[path = "decoder_ogg_admission_20261109.rs"]
mod admission;

struct Bytes(Vec<u8>);
impl AdmittedSource for Bytes {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"ogg-framing".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        c.check()?;
        dst.copy_from_slice(
            self.0
                .get(at as usize..at as usize + dst.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn stream(bytes: Vec<u8>) -> Stream {
    let len = bytes.len() as u64;
    Stream::new(
        Access {
            source: Arc::new(Mutex::new(Box::new(Bytes(bytes)))),
            cancel: Cancellation::default(),
            meter: Arc::new(Mutex::new(source::Meter {
                remaining: 64 * 1024 * 1024,
                ..source::Meter::default()
            })),
            facts: Arc::new(Mutex::new(Facts::default())),
            len,
        },
        Kind::Ogg,
    )
}
fn headers() -> Vec<Vec<u8>> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../dev/artifacts/decoder-symphonia-expansion-20261018-r1/fixtures-r2/vorbis-stereo.ogg",
    );
    let b = std::fs::read(path).unwrap();
    let mut out = vec![];
    let mut packet = vec![];
    let mut at = 0;
    while out.len() < 3 {
        let laces = &b[at + 27..at + 27 + b[at + 26] as usize];
        let mut payload = at + 27 + laces.len();
        for n in laces {
            packet.extend_from_slice(&b[payload..payload + *n as usize]);
            payload += *n as usize;
            if *n < 255 {
                out.push(std::mem::take(&mut packet));
                if out.len() == 3 {
                    break;
                }
            }
        }
        at = payload;
    }
    for (i, h) in out.iter().enumerate() {
        validate_vorbis_header(i, h, &Cancellation::default()).unwrap();
    }
    out
}
fn page(seq: u32, flags: u8, granule: u64, laces: &[u8], payload: &[u8]) -> Vec<u8> {
    assert!(laces.len() <= 255);
    assert_eq!(
        laces.iter().map(|n| *n as usize).sum::<usize>(),
        payload.len()
    );
    let mut p = b"OggS".to_vec();
    p.extend([0, flags]);
    p.extend(granule.to_le_bytes());
    p.extend(7u32.to_le_bytes());
    p.extend(seq.to_le_bytes());
    p.extend([0; 4]);
    p.push(laces.len() as u8);
    p.extend(laces);
    p.extend(payload);
    let crc = ogg_crc(&p);
    p[22..26].copy_from_slice(&crc.to_le_bytes());
    p
}
fn laces(n: usize) -> Vec<u8> {
    let mut v = vec![255; n / 255];
    v.push((n % 255) as u8);
    v
}
fn prefix(h: &[Vec<u8>]) -> Vec<Vec<u8>> {
    h.iter()
        .enumerate()
        .map(|(i, h)| page(i as u32, if i == 0 { 2 } else { 0 }, 0, &laces(h.len()), h))
        .collect()
}
fn append_audio(pages: &mut Vec<Vec<u8>>, n: usize, first: u8) {
    let all = laces(n);
    let mut offset = 0;
    for (i, ls) in all.chunks(255).enumerate() {
        let bytes = ls.iter().map(|n| *n as usize).sum::<usize>();
        let mut data = vec![0; bytes];
        if offset == 0 && !data.is_empty() {
            data[0] = first;
        }
        let last = offset + bytes == n && ls.last() != Some(&255);
        pages.push(page(
            pages.len() as u32,
            if i != 0 { 1 } else { 0 } | if last { 4 } else { 0 },
            if last { 100 } else { u64::MAX },
            ls,
            &data,
        ));
        offset += bytes;
    }
}
fn collect_pages(pages: &[Vec<u8>]) -> Stream {
    let mut s = stream(pages.concat());
    for expected in pages {
        assert!(s.next().unwrap());
        assert_eq!(&s.buf, expected);
    }
    assert!(!s.next().unwrap());
    s
}
#[test]
fn headers_end_mid_page_audio_continues_and_returned_bytes_are_exact() {
    let h = headers();
    let mut pages = prefix(&h[..2]);
    let mut ls = laces(h[2].len());
    ls.extend([2, 255]);
    let mut payload = h[2].clone();
    payload.extend([0, 88]);
    payload.extend(vec![0; 255]);
    pages.push(page(2, 0, 0, &ls, &payload));
    // A zero terminator completes the existing 255-byte packet, not an empty one.
    pages.push(page(3, 1 | 4, 100, &[0], &[]));
    let s = collect_pages(&pages);
    assert_eq!(
        s.appended_packet_bytes,
        h.iter().map(Vec::len).sum::<usize>()
    );
    assert_eq!(s.packet.capacity(), 0);
    assert_eq!(s.packet_len, 0);
    assert_eq!(s.packet_first, None);
}
#[test]
fn audio_cap_and_cap_plus_one_keep_bounds_without_accumulator_allocation() {
    let h = headers();
    let header_bytes = h.iter().map(Vec::len).sum::<usize>();
    let mut pages = prefix(&h);
    append_audio(&mut pages, MAX_PACKET_BYTES, 0);
    let s = collect_pages(&pages);
    assert_eq!(s.appended_packet_bytes, header_bytes);
    assert_eq!(s.packet.capacity(), 0);
    println!(
        "Audio payload bytes={} extra accumulator copies=0 (legacy={}); audio accumulator Vec capacity=0 (legacy at least={})",
        MAX_PACKET_BYTES, MAX_PACKET_BYTES, MAX_PACKET_BYTES
    );
    let mut pages = prefix(&h);
    append_audio(&mut pages, MAX_PACKET_BYTES + 1, 0);
    let mut s = stream(pages.concat());
    let e = loop {
        match s.next() {
            Ok(true) => {}
            Err(e) => break e,
            Ok(false) => panic!("cap overflow admitted"),
        }
    };
    assert!(matches!(e, Error::Limit("Ogg packet bytes")));
    assert_eq!(s.appended_packet_bytes, header_bytes);
    assert_eq!(s.packet.capacity(), 0);
}
#[test]
fn audio_empty_odd_first_bit_and_continuation_refusals_are_preserved() {
    let h = headers();
    for (n, first) in [(0, 0), (1, 1), (256, 1)] {
        let mut pages = prefix(&h);
        append_audio(&mut pages, n, first);
        let mut s = stream(pages.concat());
        for _ in 0..3 {
            assert!(s.next().unwrap());
        }
        assert!(matches!(
            s.next(),
            Err(Error::Invalid("Vorbis audio packet"))
        ));
    }
    for continuation in [false, true] {
        let mut pages = prefix(&h);
        pages.push(page(3, 0, u64::MAX, &[255], &[0; 255]));
        if continuation {
            pages.push(page(4, 0, 100, &[0], &[]));
        }
        let mut s = stream(pages.concat());
        for _ in 0..4 {
            assert!(s.next().unwrap());
        }
        assert!(matches!(
            s.next(),
            Err(Error::Invalid(
                "Ogg sequence/continuation" | "missing complete Ogg EOS"
            ))
        ));
    }
}
#[test]
fn header_cap_and_cross_page_materialization_stay_equivalent() {
    let h = headers();
    for n in [HEADER_PACKET, HEADER_PACKET + 1] {
        // Valid comment packet: a long vendor string, zero user comments, framing bit.
        let mut comment = b"\x03vorbis".to_vec();
        comment.extend(((n - 16) as u32).to_le_bytes());
        comment.resize(n - 5, b'x');
        comment.extend(0u32.to_le_bytes());
        comment.push(1);
        let mut pages = prefix(&h[..1]);
        let ls = laces(n);
        let mut at = 0;
        for (i, chunk) in ls.chunks(255).enumerate() {
            let bytes = chunk.iter().map(|v| *v as usize).sum::<usize>();
            pages.push(page(
                pages.len() as u32,
                if i > 0 { 1 } else { 0 },
                0,
                chunk,
                &comment[at..at + bytes],
            ));
            at += bytes;
        }
        let mut s = stream(pages.concat());
        assert!(s.next().unwrap());
        assert!(s.next().unwrap());
        if n == HEADER_PACKET {
            assert!(s.next().unwrap());
            assert_eq!(s.headers, 2);
            assert_eq!(s.packet_len, 0);
        } else {
            assert!(matches!(s.next(), Err(Error::Limit("Ogg packet bytes"))));
        }
    }
}
#[test]
fn page_crc_sequence_granule_eos_and_truncation_checks_stay_active() {
    let h = headers();
    for case in ["crc", "sequence", "granule", "truncation", "eos"] {
        let mut pages = prefix(&h);
        if case == "granule" {
            pages.push(page(3, 0, 10, &[1], &[0]));
        }
        let seq = pages.len() as u32 + if case == "sequence" { 1 } else { 0 };
        let mut p = page(
            seq,
            4,
            if case == "granule" {
                9
            } else if case == "eos" {
                u64::MAX
            } else {
                100
            },
            &[1],
            &[0],
        );
        if case == "crc" {
            *p.last_mut().unwrap() ^= 2;
        }
        if case == "truncation" {
            p.pop();
        }
        pages.push(p);
        let mut s = stream(pages.concat());
        let e = loop {
            match s.next() {
                Ok(true) => {}
                Err(e) => break e,
                Ok(false) => panic!("invalid {case} admitted"),
            }
        };
        assert!(matches!(e, Error::Invalid(_)), "{case}: {e:?}");
    }
}
