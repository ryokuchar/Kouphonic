// GPL-3.0-only. Synthetic physical-unit reuse, source extent and failure controls.
use super::*;
use std::io::Read;

type Calls = Arc<Mutex<Vec<(u64, usize)>>>;
struct Bytes {
    bytes: Vec<u8>,
    calls: Calls,
    fault_at: Option<(u64, bool)>,
}
impl AdmittedSource for Bytes {
    fn identity(&self) -> SourceIdentity {
        unreachable!("private read-path fixture")
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        self.calls.lock().unwrap().push((at, dst.len()));
        dst.copy_from_slice(&self.bytes[at as usize..at as usize + dst.len()]);
        if let Some((offset, cancel)) = self.fault_at {
            if at == offset && dst.len() != 4 {
                if cancel {
                    c.request();
                }
                return Err(io::Error::from_raw_os_error(5));
            }
        }
        Ok(())
    }
}
fn stream(bytes: Vec<u8>, kind: Kind, fault_at: Option<(u64, bool)>) -> (Stream, Calls) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let len = bytes.len() as u64;
    let access = Access {
        source: Arc::new(Mutex::new(Box::new(Bytes {
            bytes,
            calls: calls.clone(),
            fault_at,
        }))),
        cancel: Cancellation::default(),
        meter: Arc::new(Mutex::new(source::Meter {
            remaining: MAX_HEADER_BYTES,
            ..Default::default()
        })),
        facts: Arc::new(Mutex::new(Facts::default())),
        len,
    };
    let mut stream = Stream::new(access, kind);
    if kind == Kind::Ogg {
        stream.headers = 3;
        stream.serial = Some(7);
        stream.seq = 3;
    }
    (stream, calls)
}
fn mp3(size: usize, bitrate: u8) -> Vec<u8> {
    let mut frame = vec![0; size];
    frame[..4].copy_from_slice(&[0xff, 0xfb, bitrate, 0]);
    frame
}
fn page(seq: u32, laces: &[u8], eos: bool) -> Vec<u8> {
    let mut page = b"OggS".to_vec();
    page.extend([0, if eos { 4 } else { 0 }]);
    page.extend(
        if laces.is_empty() {
            u64::MAX
        } else {
            100 + u64::from(seq)
        }
        .to_le_bytes(),
    );
    page.extend(7u32.to_le_bytes());
    page.extend(seq.to_le_bytes());
    page.extend([0; 4]);
    page.push(laces.len() as u8);
    page.extend(laces);
    page.extend((0..laces.iter().map(|n| usize::from(*n)).sum::<usize>()).map(|i| (i * 2) as u8));
    // Independent bit recurrence, rather than the production CRC lookup table.
    let mut crc = 0u32;
    for byte in &page {
        crc ^= u32::from(*byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x04c1_1db7
            };
        }
    }
    page[22..26].copy_from_slice(&crc.to_le_bytes());
    page
}
#[test]
fn mp3_varying_frames_reuse_backing_without_read_ahead_or_extent_changes() {
    let frames = [
        mp3(417, 0x90),
        mp3(626, 0xb0),
        mp3(417, 0x90),
        mp3(626, 0xb0),
    ];
    let (mut stream, calls) = stream(frames.concat(), Kind::Mp3, None);
    let mut output = [0xa5; 1024];
    let mut backing = std::ptr::null();
    for (index, frame) in frames.iter().enumerate() {
        let count = stream.read(&mut output).unwrap();
        assert_eq!(count, frame.len());
        assert_eq!(&output[..count], frame);
        assert!(output[count..].iter().all(|b| *b == 0xa5));
        if index <= 1 {
            backing = stream.buf.as_ptr();
        }
        assert_eq!(stream.buf.as_ptr(), backing);
        assert_eq!(stream.buf.capacity(), if index == 0 { 417 } else { 626 });
        output.fill(0xa5);
    }
    assert_eq!(stream.read(&mut output).unwrap(), 0);
    assert_eq!(stream.units, 4);
    assert_eq!(
        *calls.lock().unwrap(),
        [
            (0, 10),
            (0, 4),
            (0, 417),
            (417, 4),
            (417, 626),
            (1043, 4),
            (1043, 417),
            (1460, 4),
            (1460, 626)
        ]
    );
    assert_eq!(stream.access.meter.lock().unwrap().bytes, 2112);
}

#[test]
fn partially_consumed_unit_remains_owned_until_its_last_byte() {
    let frames = [mp3(417, 0x90), mp3(626, 0xb0)];
    let (mut stream, calls) = stream(frames.concat(), Kind::Mp3, None);
    let mut output = [0; 127];
    let mut collected = Vec::new();
    for count in [127, 127, 127, 36] {
        assert_eq!(stream.read(&mut output).unwrap(), count);
        collected.extend_from_slice(&output[..count]);
        assert_eq!(calls.lock().unwrap().len(), 3);
    }
    assert_eq!(collected, frames[0]);
    assert_eq!(stream.units, 1);
    loop {
        let count = stream.read(&mut output).unwrap();
        if count == 0 {
            break;
        }
        collected.extend_from_slice(&output[..count]);
    }
    assert_eq!(collected, frames.concat());
    assert_eq!(stream.units, 2);
}
#[test]
fn ogg_varying_pages_reuse_backing_with_exact_bytes_counts_and_eos() {
    let pages = [
        page(3, &[255, 254], false),
        page(4, &[2], false),
        page(5, &[255, 254], true),
    ];
    let (mut stream, calls) = stream(pages.concat(), Kind::Ogg, None);
    let mut output = [0xa5; 1024];
    let mut backing = std::ptr::null();
    for (index, page) in pages.iter().enumerate() {
        assert_eq!(stream.read(&mut output).unwrap(), page.len());
        assert_eq!(&output[..page.len()], page);
        assert!(output[page.len()..].iter().all(|b| *b == 0xa5));
        if index == 0 {
            backing = stream.buf.as_ptr();
        }
        assert_eq!(stream.buf.as_ptr(), backing);
        assert_eq!(stream.buf.capacity(), 538);
        output.fill(0xa5);
    }
    assert_eq!(stream.read(&mut output).unwrap(), 0);
    assert_eq!(stream.access.facts.lock().unwrap().end_granule, Some(105));
    assert_eq!(
        *calls.lock().unwrap(),
        [
            (0, 27),
            (27, 2),
            (29, 509),
            (538, 27),
            (565, 1),
            (566, 2),
            (568, 27),
            (595, 2),
            (597, 509)
        ]
    );
    assert_eq!(stream.access.meter.lock().unwrap().bytes, 1106);
}
#[test]
fn failed_reused_refill_is_sticky_and_never_delivers_partial_bytes() {
    for kind in [Kind::Mp3, Kind::Ogg] {
        for simultaneous_cancel in [false, true] {
            let (bytes, fault_offset) = if kind == Kind::Mp3 {
                (mp3(417, 0x90).repeat(2), 417)
            } else {
                ([page(3, &[2], false), page(4, &[2], true)].concat(), 58)
            };
            let (mut stream, calls) =
                stream(bytes, kind, Some((fault_offset, simultaneous_cancel)));
            let mut output = [0xa5; 1024];
            assert!(stream.read(&mut output).unwrap() > 0);
            output.fill(0xa5);
            assert!(stream.read(&mut output).is_err());
            let read_calls = calls.lock().unwrap().len();
            assert!(stream.read(&mut output).is_err());
            assert_eq!(calls.lock().unwrap().len(), read_calls);
            assert_eq!(output, [0xa5; 1024]);
            assert!(
                matches!(source::complete(&stream.access.meter, &stream.access.cancel, Ok(())), Err(Error::Io(e)) if e.raw_os_error() == Some(5))
            );
        }
    }
}

#[test]
fn empty_ogg_pages_reuse_backing_through_read_and_preserve_crc_and_eof() {
    let pages = [
        page(3, &[255, 254], false),
        page(4, &[], false),
        page(5, &[2], false),
        page(6, &[], true),
    ];
    let (mut stream, calls) = stream(pages.concat(), Kind::Ogg, None);
    let mut output = [0xa5; 16];
    let mut backing: *const u8 = std::ptr::null();
    for (index, page) in pages.iter().enumerate() {
        let mut collected = Vec::new();
        while collected.len() < page.len() {
            output.fill(0xa5);
            let count = stream.read(&mut output).unwrap();
            assert!(count > 0 && count <= page.len() - collected.len());
            collected.extend_from_slice(&output[..count]);
            assert!(output[count..].iter().all(|b| *b == 0xa5));
            if index == 0 && backing.is_null() {
                backing = stream.buf.as_ptr();
            }
            assert_eq!(stream.buf.as_ptr(), backing);
            assert_eq!(stream.buf.capacity(), 538);
        }
        assert_eq!(collected, *page);
        assert_eq!(stream.granule, Some(if index < 2 { 103 } else { 105 }));
        assert_eq!(
            stream.access.facts.lock().unwrap().end_granule,
            if index == 3 { Some(105) } else { None }
        );
    }
    for _ in 0..2 {
        output.fill(0xa5);
        assert_eq!(stream.read(&mut output).unwrap(), 0);
        assert_eq!(output, [0xa5; 16]);
    }
    assert_eq!(stream.units, 4);
    assert_eq!(stream.access.meter.lock().unwrap().bytes, 622);
    assert_eq!(
        *calls.lock().unwrap(),
        [
            (0, 27),
            (27, 2),
            (29, 509),
            (538, 27),
            (565, 27),
            (592, 1),
            (593, 2),
            (595, 27)
        ]
    );

    // Corrupt the empty page's stored CRC after generating it independently.
    // Neither its physical header nor partial reused bytes may escape Read.
    let mut corrupt = pages.concat();
    corrupt[pages[0].len() + 22] ^= 1;
    let (mut stream, calls) = self::stream(corrupt, Kind::Ogg, None);
    let mut output = [0xa5; 1024];
    assert_eq!(stream.read(&mut output).unwrap(), pages[0].len());
    output.fill(0xa5);
    assert!(stream.read(&mut output).is_err());
    let acquired = calls.lock().unwrap().len();
    assert!(stream.read(&mut output).is_err());
    assert_eq!(calls.lock().unwrap().len(), acquired);
    assert_eq!(output, [0xa5; 1024]);
    assert!(matches!(
        source::complete(&stream.access.meter, &stream.access.cancel, Ok(())),
        Err(Error::Invalid("Ogg page CRC"))
    ));
}
