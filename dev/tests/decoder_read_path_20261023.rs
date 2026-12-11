// GPL-3.0-only. Decoder framing allocation/CRC equivalence controls.
use super::*;

type Calls = Arc<Mutex<Vec<(u64, usize)>>>;
struct Traced {
    bytes: Vec<u8>,
    calls: Calls,
    cancel_on_read: bool,
    fail: bool,
    fault_from: u64,
}
impl AdmittedSource for Traced {
    fn identity(&self) -> SourceIdentity {
        unreachable!("private framing control")
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        self.calls.lock().unwrap().push((at, dst.len()));
        dst.copy_from_slice(&self.bytes[at as usize..at as usize + dst.len()]);
        if self.cancel_on_read && at >= self.fault_from {
            c.request();
        }
        if self.fail && at >= self.fault_from {
            return Err(io::Error::from_raw_os_error(5));
        }
        Ok(())
    }
}
fn access(bytes: Vec<u8>) -> (Access, Calls) {
    let calls = Arc::new(Mutex::new(vec![]));
    let len = bytes.len() as u64;
    (
        Access {
            source: Arc::new(Mutex::new(Box::new(Traced {
                bytes,
                calls: calls.clone(),
                cancel_on_read: false,
                fail: false,
                fault_from: 0,
            }))),
            cancel: Cancellation::default(),
            meter: Arc::new(Mutex::new(source::Meter {
                remaining: MAX_HEADER_BYTES,
                ..source::Meter::default()
            })),
            facts: Arc::new(Mutex::new(Facts::default())),
            len,
        },
        calls,
    )
}
// Retained pre-change bit recurrence is independent of the production table.
fn reference_crc(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for b in bytes {
        crc ^= u32::from(*b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    crc
}
#[test]
fn crc_matches_bit_recurrence_and_known_vector() {
    assert_eq!(ogg_crc(b"123456789"), 0x89a1_897f);
    assert_eq!(ogg_crc(&[]), 0);
    for a in 0..=255u8 {
        for b in 0..=255u8 {
            assert_eq!(ogg_crc(&[a, b]), reference_crc(&[a, b]));
        }
    }
    let bytes: Vec<_> = (0..65_307).map(|i| (i * 73 + i / 251) as u8).collect();
    for n in [1, 27, 255, MAX_READ_BYTES, bytes.len()] {
        assert_eq!(ogg_crc(&bytes[..n]), reference_crc(&bytes[..n]));
    }
}
fn audio_page(laces: &[u8], eos: bool) -> Vec<u8> {
    let payload = laces.iter().map(|n| usize::from(*n)).sum::<usize>();
    let mut page = b"OggS".to_vec();
    page.extend([0, if eos { 4 } else { 0 }]);
    page.extend(100u64.to_le_bytes());
    page.extend(7u32.to_le_bytes());
    page.extend(3u32.to_le_bytes());
    page.extend([0; 4]);
    page.push(laces.len() as u8);
    page.extend(laces);
    page.extend((0..payload).map(|i| (i * 2) as u8));
    let crc = reference_crc(&page);
    page[22..26].copy_from_slice(&crc.to_le_bytes());
    page
}
fn audio_stream(page: Vec<u8>) -> (Stream, Calls) {
    let (access, calls) = access(page);
    let mut s = Stream::new(access, Kind::Ogg);
    s.serial = Some(7);
    s.seq = 3;
    s.headers = 3;
    (s, calls)
}
#[test]
fn ogg_page_preserves_exact_bytes_bounded_reads_meter_and_eof() {
    // Largest lacing table, completed packet, and payload crossing the read cap.
    let mut laces = [255; 255];
    laces[254] = 254;
    let page = audio_page(&laces, true);
    let (mut s, calls) = audio_stream(page.clone());
    let initial_budget = s.access.meter.lock().unwrap().remaining;
    assert!(s.next().unwrap());
    assert_eq!(s.buf, page);
    assert_eq!(s.at, page.len() as u64);
    assert_eq!(s.access.facts.lock().unwrap().end_granule, Some(100));
    assert!(!s.next().unwrap());
    assert_eq!(
        *calls.lock().unwrap(),
        [(0, 27), (27, 255), (282, MAX_READ_BYTES), (33_050, 32_256)]
    );
    let meter = s.access.meter.lock().unwrap();
    assert_eq!(meter.bytes, page.len() as u64);
    assert_eq!(meter.remaining, initial_budget - page.len() as u64);
    assert_eq!(meter.max_read, MAX_READ_BYTES);
    assert_eq!(s.appended_packet_bytes, 0);
    assert_eq!(s.packet.capacity(), 0);
}
#[test]
fn ogg_crc_truncation_and_read_budget_failures_preserve_causes() {
    let page = audio_page(&[2], true);
    let mut corrupt = page.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    let (mut s, _) = audio_stream(corrupt);
    assert!(matches!(s.next(), Err(Error::Invalid("Ogg page CRC"))));
    assert_eq!(s.at, 0);
    assert_eq!(s.access.facts.lock().unwrap().end_granule, None);

    let (mut s, calls) = audio_stream(page[..page.len() - 1].to_vec());
    assert!(matches!(
        s.next(),
        Err(Error::Invalid("truncated encoded extent"))
    ));
    assert_eq!(*calls.lock().unwrap(), [(0, 27), (27, 1)]);
    assert_eq!(s.access.meter.lock().unwrap().bytes, 28);

    let (mut s, calls) = audio_stream(page);
    s.access.meter.lock().unwrap().remaining = 29;
    assert!(matches!(
        s.next(),
        Err(Error::Limit("source operation read budget"))
    ));
    assert_eq!(*calls.lock().unwrap(), [(0, 27), (27, 1)]);
    assert_eq!(s.access.meter.lock().unwrap().remaining, 1);
}
#[test]
fn fixed_reads_preserve_empty_range_cancellation_and_io_precedence() {
    let (access, calls) = access(vec![4; MAX_READ_BYTES + 1]);
    assert_eq!(access.array::<4>(0).unwrap(), [4; 4]);
    assert_eq!(access.array::<0>(access.len).unwrap(), []);
    assert!(matches!(
        access.array::<4>(u64::MAX),
        Err(Error::Invalid("truncated encoded extent"))
    ));
    access.cancel.request();
    assert!(matches!(access.array::<0>(0), Err(Error::Canceled)));
    assert_eq!(*calls.lock().unwrap(), [(0, 4)]);

    for fail in [false, true] {
        let (access, calls) = self::access(vec![9; MAX_READ_BYTES + 1]);
        *access.source.lock().unwrap() = Box::new(Traced {
            bytes: vec![9; MAX_READ_BYTES + 1],
            calls: calls.clone(),
            cancel_on_read: true,
            fail,
            fault_from: 0,
        });
        let result = access.get(0, MAX_READ_BYTES + 1);
        if fail {
            assert!(matches!(result, Err(Error::Io(e)) if e.raw_os_error() == Some(5)));
        } else {
            assert!(matches!(result, Err(Error::Canceled)));
        }
        assert_eq!(*calls.lock().unwrap(), [(0, MAX_READ_BYTES)]);
        assert_eq!(access.meter.lock().unwrap().bytes, MAX_READ_BYTES as u64);
    }
}
#[test]
fn ogg_payload_failure_retains_original_cause_without_exposing_page() {
    for fail in [false, true] {
        let page = audio_page(&[2], true);
        let (mut s, calls) = audio_stream(page.clone());
        *s.access.source.lock().unwrap() = Box::new(Traced {
            bytes: page,
            calls: calls.clone(),
            cancel_on_read: true,
            fail,
            fault_from: 28,
        });
        let mut dst = [0xa5; 8];
        assert!(io::Read::read(&mut s, &mut dst).is_err());
        assert!(io::Read::read(&mut s, &mut dst).is_err());
        assert_eq!(dst, [0xa5; 8]);
        assert_eq!(s.at, 0);
        assert!(s.buf.is_empty());
        assert_eq!(*calls.lock().unwrap(), [(0, 27), (27, 1), (28, 2)]);
        let error = source::complete(&s.access.meter, &s.access.cancel, Ok(())).unwrap_err();
        if fail {
            assert!(matches!(error, Error::Io(e) if e.raw_os_error() == Some(5)));
        } else {
            assert!(matches!(error, Error::Canceled));
        }
    }
}
#[test]
fn mp3_fixed_headers_keep_original_reads_frames_tag_and_eof() {
    let mut frame = vec![0; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
    let mut bytes = frame.repeat(2);
    bytes.extend(b"TAG");
    bytes.resize(bytes.len() + 125, 0);
    let (access, calls) = access(bytes);
    let mut s = Stream::new(access, Kind::Mp3);
    for _ in 0..2 {
        assert!(s.next().unwrap());
        assert_eq!(s.buf, frame);
    }
    assert!(s.next().unwrap());
    assert!(s.buf.is_empty());
    assert!(!s.next().unwrap());
    assert_eq!(s.units, 2);
    assert_eq!(
        *calls.lock().unwrap(),
        [(0, 10), (0, 4), (0, 417), (417, 4), (417, 417), (834, 3)]
    );
    assert_eq!(s.access.meter.lock().unwrap().bytes, 855);
}
