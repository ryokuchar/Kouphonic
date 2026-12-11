// SPDX-License-Identifier: GPL-3.0-only
// Synthetic framing controls; no physical device or personal audio.
use super::*;
use std::io::Read;

type Calls = Arc<Mutex<Vec<(u64, usize)>>>;
struct Source {
    bytes: Vec<u8>,
    len: u64,
    calls: Calls,
    changed_header: Option<(usize, u8)>,
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"synthetic-mp3-admission".to_vec(),
            size: self.len,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.len
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        c.check()?;
        self.calls.lock().unwrap().push((at, dst.len()));
        dst.copy_from_slice(
            self.bytes
                .get(at as usize..at as usize + dst.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        if at == 0
            && dst.len() > 10
            && let Some((index, mask)) = self.changed_header
        {
            dst[index] ^= mask;
        }
        Ok(())
    }
}
fn stream(bytes: Vec<u8>, len: u64, changed_header: Option<(usize, u8)>) -> (Stream, Calls) {
    let calls = Arc::new(Mutex::new(vec![]));
    let access = Access {
        source: Arc::new(Mutex::new(Box::new(Source {
            bytes,
            len,
            calls: calls.clone(),
            changed_header,
        }))),
        cancel: Cancellation::default(),
        meter: Arc::new(Mutex::new(source::Meter {
            remaining: MAX_HEADER_BYTES,
            ..Default::default()
        })),
        facts: Arc::new(Mutex::new(Facts::default())),
        len,
    };
    (Stream::new(access, Kind::Mp3), calls)
}
fn xing(version: u8, rate_index: u8, mono: bool, count: u32) -> Vec<u8> {
    let h = [
        0xff,
        0xe3 | (version << 3),
        0x90 | (rate_index << 2),
        if mono { 0xc0 } else { 0 },
    ];
    let mut bytes = vec![0; mp3_header(&h).unwrap().0];
    bytes[..4].copy_from_slice(&h);
    let side = match (version, mono) {
        (3, true) => 17,
        (3, false) => 32,
        (_, true) => 9,
        (_, false) => 17,
    };
    bytes[4 + side..8 + side].copy_from_slice(b"Xing");
    bytes[8 + side..12 + side].copy_from_slice(&1u32.to_be_bytes());
    bytes[12 + side..16 + side].copy_from_slice(&count.to_be_bytes());
    bytes
}

#[test]
fn impossible_xing_count_rejects_long_virtual_source_after_one_frame() {
    for version in [3, 2, 0] {
        for rate in 0..3 {
            for mono in [false, true] {
                let bytes = xing(version, rate, mono, u32::MAX);
                let size = bytes.len();
                let (mut s, calls) = stream(bytes, 8 * 1024 * 1024 * 1024, None);
                let mut output = [0xa5; 2048];
                assert!(s.read(&mut output).is_err());
                assert_eq!(output, [0xa5; 2048]);
                assert!(matches!(
                    s.access.meter.lock().unwrap().fault,
                    Some(Error::Invalid("MP3 declared frame count"))
                ));
                assert_eq!(*calls.lock().unwrap(), [(0, 10), (0, 4), (0, size)]);
                assert!(s.read(&mut output).is_err());
                assert_eq!(calls.lock().unwrap().len(), 3);
            }
        }
    }
}

#[test]
fn shortest_admitted_frames_and_id3v1_remain_within_count_bound() {
    // Independently tabulated unpadded frame lengths at each standard rate.
    for (version, lengths) in [(3, [104, 96, 144]), (2, [26, 24, 36]), (0, [52, 48, 72])] {
        for (rate, minimum) in lengths.into_iter().enumerate() {
            for mono in [false, true] {
                for padded in [false, true] {
                    for trailer in [false, true] {
                        let mut bytes = xing(version, rate as u8, mono, 3);
                        let mut audio = vec![0; minimum + usize::from(padded)];
                        audio[..4].copy_from_slice(&[
                            0xff,
                            0xe3 | (version << 3),
                            0x10 | ((rate as u8) << 2) | (u8::from(padded) << 1),
                            if mono { 0xc0 } else { 0 },
                        ]);
                        bytes.extend(audio.repeat(3));
                        if trailer {
                            let mut tag = [0; 128];
                            tag[..3].copy_from_slice(b"TAG");
                            bytes.extend(tag);
                        }
                        let len = bytes.len() as u64;
                        let (mut s, _) = stream(bytes, len, None);
                        while s.next().unwrap() {}
                        assert_eq!(s.units, 4);
                        assert_eq!(s.at, len);
                    }
                }
            }
        }
    }
}

#[test]
fn count_extent_boundary_accepts_exact_fit_and_refuses_one_byte_short() {
    for (version, lengths) in [(3, [104, 96, 144]), (2, [26, 24, 36]), (0, [52, 48, 72])] {
        for (rate, minimum) in lengths.into_iter().enumerate() {
            let bytes = xing(version, rate as u8, false, 3);
            let exact_len = bytes.len() as u64 + 3 * minimum;
            let (mut exact, _) = stream(bytes.clone(), exact_len, None);
            assert!(exact.next().unwrap());
            assert_eq!(exact.units, 1);
            let (mut short, calls) = stream(bytes, exact_len - 1, None);
            assert!(matches!(
                short.next(),
                Err(Error::Invalid("MP3 declared frame count"))
            ));
            assert_eq!(short.units, 0);
            assert_eq!(calls.lock().unwrap().len(), 3);
        }
    }
}

#[test]
fn complete_frame_header_must_match_extent_header_before_publication() {
    for changed in [(2, 0x10), (2, 4), (2, 2), (3, 2)] {
        let bytes = xing(3, 0, false, 1);
        let len = bytes.len() as u64 + 417;
        let (mut s, calls) = stream(bytes, len, Some(changed));
        let mut output = [0xa5; 2048];
        assert!(s.read(&mut output).is_err());
        assert_eq!(output, [0xa5; 2048]);
        assert!(matches!(
            s.access.meter.lock().unwrap().fault,
            Some(Error::Invalid("changed MP3 frame header"))
        ));
        assert!(s.read(&mut output).is_err());
        assert_eq!(calls.lock().unwrap().len(), 3);
        assert_eq!(s.units, 0);
        assert_eq!(s.at, 0);
    }
}
