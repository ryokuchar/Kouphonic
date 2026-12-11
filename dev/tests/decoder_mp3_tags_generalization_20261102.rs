// GPL-3.0-only. Explicit metadata presentation and independently decoded synthetic audio.
use super::*;
use std::path::PathBuf;
#[path = "decoder_mp3_crc_product_20261102.rs"]
mod crc_product;
struct Memory {
    bytes: Arc<Vec<u8>>,
}
impl AdmittedSource for Memory {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"generated-d07-mp3-metadata".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], c: &Cancellation) -> io::Result<()> {
        c.check()?;
        assert!(out.len() <= MAX_READ_BYTES);
        out.copy_from_slice(
            self.bytes
                .get(at as usize..at as usize + out.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../dev/tests/fixtures/decoder-regressions/mp3-tags")
}
const TAG_CASES: &str = include_str!("fixtures/decoder-regressions/mp3-tags/tags.tsv");
const INFO_CASES: &str = include_str!("fixtures/decoder-regressions/mp3-tags/info.tsv");
const TAG_HEADERS: &[u8] = include_bytes!("fixtures/decoder-regressions/mp3-tags/tags.bin");

fn case_bytes(row: &[&str]) -> Vec<u8> {
    assert_eq!(row.len(), 14);
    let offset = row[12].parse::<usize>().unwrap();
    let len = row[13].parse::<usize>().unwrap();
    let mut bytes = TAG_HEADERS[offset..offset + len].to_vec();
    bytes.extend(std::fs::read(root().join(format!("{}.mp3", row[7]))).unwrap());
    bytes
}

fn case_oracle(row: &[&str]) -> Vec<f32> {
    let channels = row[3].parse::<usize>().unwrap();
    let coded_frames = row[6].parse::<usize>().unwrap();
    let leading = row[9].parse::<usize>().unwrap();
    let trailing = row[10].parse::<usize>().unwrap();
    let pcm = std::fs::read(root().join(format!("{}.f32", row[7]))).unwrap();
    let frame_bytes = channels * 4;
    assert_eq!(pcm.len(), coded_frames * frame_bytes);
    pcm[leading * frame_bytes..(coded_frames - trailing) * frame_bytes]
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
        .collect()
}

fn named_case(name: &str) -> Vec<&'static str> {
    TAG_CASES
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>())
        .find(|row| row[0] == name)
        .unwrap_or_else(|| panic!("Unknown MP3 regression case {name}"))
}
fn source(bytes: &Arc<Vec<u8>>) -> Box<dyn AdmittedSource> {
    Box::new(Memory {
        bytes: bytes.clone(),
    })
}
fn segment() -> Segment {
    Segment {
        source_generation: 1,
        decode_generation: 1,
        track_segment: 1,
        handoff_ticket: None,
    }
}
fn suffix(d: &mut Decoder, oracle: &[f32], start: u64, name: &str) {
    let channels = d.spec().channels;
    let total = oracle.len() / channels;
    let mut at = start as usize;
    let mut pcm = [f32::NAN; 1024];
    for _ in 0..10000 {
        match d
            .read(d.segment(), Output::F32(&mut pcm[..512 * channels]))
            .unwrap_or_else(|e| panic!("{name} at {at}: {e:?}"))
        {
            Read::Chunk(chunk) => {
                assert_eq!(chunk.start_frame, at as u64);
                assert!((1..=512).contains(&chunk.frames));
                for (i, value) in pcm[..chunk.frames * channels].iter().enumerate() {
                    assert!(
                        (*value - oracle[at * channels + i]).abs() <= 4e-5,
                        "{name} sample {} actual {value} independent {}",
                        at * channels + i,
                        oracle[at * channels + i]
                    );
                }
                at += chunk.frames;
            }
            Read::End(end) => {
                assert_eq!(at, total, "{name}");
                assert_eq!(end.observed_frames, total as u64);
                return;
            }
        }
    }
    panic!("{name} missing actual EOF");
}
#[test]
fn d07_real_metadata_independent_pcm_count_trim_probe_seek_and_eof() {
    let mut cases = 0;
    let mut legs = 0;
    for row in TAG_CASES.lines() {
        let c = row.split('\t').collect::<Vec<_>>();
        let number = |n: usize| c[n].parse::<u64>().unwrap();
        let bytes = Arc::new(case_bytes(&c));
        let probe = crate::probe(source(&bytes), Cancellation::default())
            .unwrap_or_else(|e| panic!("{} probe {e:?}", c[0]));
        let mut d = Decoder::open(source(&bytes), Cancellation::default(), segment())
            .unwrap_or_else(|e| panic!("{} open {e:?}", c[0]));
        assert_eq!(d.spec(), &probe.stream);
        assert_eq!(d.spec().sample_rate, number(2) as u32);
        assert_eq!(d.spec().channels, number(3) as usize);
        assert_eq!(d.spec().channel_mask, if number(3) == 1 { 4 } else { 3 });
        assert_eq!(d.spec().native, NativeEncoding::F32);
        assert_eq!(
            d.spec().declared_frames,
            if c[1].starts_with("vbri") {
                Some(number(6))
            } else {
                None
            }
        );
        assert_eq!(
            d.spec().trim,
            if c[11] == "True" {
                Trim::DecoderOwned {
                    leading: number(9),
                    trailing: number(10),
                }
            } else {
                Trim::Unknown
            }
        );
        let oracle = case_oracle(&c);
        let total = number(8);
        assert_eq!(oracle.len(), total as usize * d.spec().channels);
        suffix(&mut d, &oracle, 0, c[0]);
        legs += 1;
        for target in [0, 1, 575.min(total), 1151.min(total), total - 1, total] {
            let old = d.segment();
            d.seek(old, target, old.decode_generation + 1)
                .unwrap_or_else(|e| panic!("{} seek {target} {e:?}", c[0]));
            suffix(&mut d, &oracle, target, c[0]);
            legs += 1;
        }
        cases += 1;
    }
    assert_eq!((cases, legs), (192, 1344));
    println!("D07_METADATA cases={cases} complete_or_suffix_eof_legs={legs}");
}
#[test]
fn d07_info_countless_with_and_without_lame_full_presentation() {
    let mut cases = 0;
    let mut lame = 0;
    let mut legs = 0;
    for row in INFO_CASES.lines() {
        let c = row.split('\t').collect::<Vec<_>>();
        assert!(c[1].starts_with("info-countless"));
        let bytes = Arc::new(case_bytes(&c));
        let probe = crate::probe(source(&bytes), Cancellation::default()).unwrap();
        let mut d = Decoder::open(source(&bytes), Cancellation::default(), segment()).unwrap();
        assert_eq!(d.spec(), &probe.stream);
        assert_eq!(d.spec().declared_frames, None);
        assert_eq!(d.spec().native, NativeEncoding::F32);
        let channels = c[3].parse::<usize>().unwrap();
        assert_eq!(d.spec().channels, channels);
        assert_eq!(d.spec().channel_mask, if channels == 1 { 4 } else { 3 });
        assert_eq!(d.spec().sample_rate, c[2].parse::<u32>().unwrap());
        assert_eq!(
            d.spec().trim,
            if c[11] == "True" {
                lame += 1;
                Trim::DecoderOwned {
                    leading: c[9].parse().unwrap(),
                    trailing: c[10].parse().unwrap(),
                }
            } else {
                Trim::Unknown
            }
        );
        let oracle = case_oracle(&c);
        let total = c[8].parse::<u64>().unwrap();
        assert_eq!(oracle.len(), total as usize * channels);
        suffix(&mut d, &oracle, 0, c[0]);
        legs += 1;
        for target in [0, 1, 575.min(total), 1151.min(total), total - 1, total] {
            let old = d.segment();
            d.seek(old, target, old.decode_generation + 1).unwrap();
            suffix(&mut d, &oracle, target, c[0]);
            legs += 1;
        }
        cases += 1;
    }
    assert_eq!((cases, lame, legs), (132, 72, 924));
    println!(
        "D07_INFO cases={cases} with_lame={lame} without_lame={} complete_or_suffix_eof_legs={legs} synthetic_encoded_payloads=12",
        cases - lame
    );
}
#[test]
fn d07_countless_max_tail_native_borrow_has_bounded_encoded_retention() {
    let mut count = 0;
    let mut peak = 0;
    for row in TAG_CASES.lines() {
        let c = row.split('\t').collect::<Vec<_>>();
        if !c[1].ends_with("lame-t3566") {
            continue;
        }
        let channels = c[3].parse::<usize>().unwrap();
        let bytes = Arc::new(case_bytes(&c));
        let oracle = case_oracle(&c);
        let mut d = Expanded::open(source(&bytes), Cancellation::default(), segment()).unwrap();
        let mut at = 0;
        let mut scratch = Vec::new();
        loop {
            match d
                .with_native(d.segment, 512, &mut scratch, |input| {
                    let NativePcm::F32(planes) = input.samples else {
                        panic!("Native F32 required")
                    };
                    assert_eq!(planes.len(), channels);
                    assert_eq!(input.chunk.start_frame, at as u64);
                    for n in 0..input.chunk.frames {
                        for ch in 0..channels {
                            assert!(
                                (planes[ch][n] - oracle[(at + n) * channels + ch]).abs() <= 4e-5
                            );
                        }
                    }
                    input.chunk.frames
                })
                .unwrap()
            {
                NativeRead::Chunk { value, .. } => at += value,
                NativeRead::End(end) => {
                    assert_eq!(at, oracle.len() / channels);
                    assert_eq!(end.observed_frames, at as u64);
                    break;
                }
            }
        }
        let tail = d.mp3_tail.as_ref().unwrap();
        assert!(tail.capacity <= 8 && tail.packets.capacity() <= 8);
        assert!(tail.peak_bytes <= 8 * 1441);
        assert!(tail.packets.is_empty());
        assert!(scratch.is_empty());
        peak = peak.max(tail.peak_bytes);
        count += 1;
    }
    assert_eq!(count, 12);
    assert_eq!(mp3_header(&[0xff, 0xe3, 0xea, 0xc0]).unwrap().0, 1441);
    println!(
        "D07_MAX_TAIL native_borrow_cases={count} maximum_retained_encoded_payload_bytes={peak} descriptor_limit=8 packet_descriptor_bytes={} encoded_payload_bound=11528",
        std::mem::size_of::<Packet>()
    );
}

fn complete_framing(bytes: Vec<u8>) -> Result<()> {
    let bytes = Arc::new(bytes);
    let length = bytes.len() as u64;
    let access = Access {
        source: Arc::new(Mutex::new(source(&bytes))),
        cancel: Cancellation::default(),
        meter: Arc::new(Mutex::new(source::Meter {
            remaining: MAX_HEADER_BYTES,
            ..Default::default()
        })),
        facts: Arc::new(Mutex::new(Facts::default())),
        len: length,
    };
    let mut stream = Stream::new(access, Kind::Mp3);
    for _ in 0..1024 {
        if !stream.next()? {
            return Ok(());
        }
    }
    panic!("Finite malformed fixture exceeded unit bound");
}
#[test]
fn d07_metadata_counts_optional_extents_versions_and_repeated_tags_stay_checked() {
    let good = case_bytes(&named_case("mp3-r44100-c2-cbr-vbri-w4.mp3"));
    let first = mp3_header(&good[..4]).unwrap().0;
    let mut cases = Vec::new();
    for delta in [-1i32, 1] {
        for offset in [46, 50] {
            let mut bad = good.clone();
            let value = be32(&bad[offset..]);
            bad[offset..offset + 4]
                .copy_from_slice(&value.checked_add_signed(delta).unwrap().to_be_bytes());
            cases.push((bad, false));
        }
    }
    for mode in 0..6 {
        let mut bad = good.clone();
        match mode {
            0 => bad[50..54].fill(0),
            1 => bad[46..50].fill(0),
            2 => bad[58..60].copy_from_slice(&5u16.to_be_bytes()),
            3 => bad[54..56].fill(255),
            4 => bad[40..42].copy_from_slice(&2u16.to_be_bytes()),
            _ => {
                bad[1] = (bad[1] & !24) | (2 << 3);
                bad[2] = 0x20;
                let size = mp3_header(&bad[..4]).unwrap().0;
                bad.truncate(size);
            }
        }
        cases.push((bad, mode == 4));
    }
    let mut repeated = good[..first].to_vec();
    repeated.extend_from_slice(&good);
    cases.push((repeated, false));
    for trim in [1, 2, 3] {
        let mut bad = good.clone();
        bad.truncate(bad.len() - trim);
        cases.push((bad, false));
    }
    let xing = case_bytes(&named_case("mp3-r44100-c2-cbr-xing-countless-f14.mp3"));
    let mut bad = xing.clone();
    bad[40..44].copy_from_slice(&16u32.to_be_bytes());
    cases.push((bad, true));
    let mut bad = xing.clone();
    bad[2] = (bad[2] & 15) | 16;
    let size = mp3_header(&bad[..4]).unwrap().0;
    bad.truncate(size);
    cases.push((bad, false));
    let first = mp3_header(&xing[..4]).unwrap().0;
    let mut repeated = xing[..first].to_vec();
    repeated.extend_from_slice(&xing);
    cases.push((repeated, false));
    let mut count = 0;
    for (bytes, unsupported) in cases {
        let error = complete_framing(bytes).unwrap_err();
        assert!(
            if unsupported {
                matches!(error, Error::Unsupported(_))
            } else {
                matches!(error, Error::Invalid(_) | Error::Io(_))
            },
            "{error:?}"
        );
        count += 1;
    }
    assert_eq!(count, 17);
    println!("D07_METADATA_NEGATIVES={count}");
}

#[test]
fn d07_opaque_id3_and_trailing_id3v1_do_not_change_mpeg_declarations() {
    for name in [
        "mp3-r44100-c2-cbr-vbri-w4",
        "mp3-r44100-c2-cbr-xing-countless-lame-t3566",
    ] {
        let row = named_case(&format!("{name}.mp3"));
        let payload = case_bytes(&row);
        let oracle = case_oracle(&row);
        let extent = 262145usize;
        let mut bytes = vec![0; extent];
        bytes[..10].copy_from_slice(b"ID3\x03\0\0\0\0\0\0");
        let size = extent - 10;
        for i in 0..4 {
            bytes[6 + i] = ((size >> (7 * (3 - i))) & 127) as u8;
        }
        bytes.extend(payload);
        let end = bytes.len();
        bytes.resize(end + 128, 0);
        bytes[end..end + 3].copy_from_slice(b"TAG");
        let bytes = Arc::new(bytes);
        let probe = crate::probe(source(&bytes), Cancellation::default()).unwrap();
        let mut d = Decoder::open(source(&bytes), Cancellation::default(), segment()).unwrap();
        assert_eq!(&probe.stream, d.spec());
        suffix(&mut d, &oracle, 0, name);
        let old = d.segment();
        let late = oracle.len() as u64 / 2 - 1;
        d.seek(old, late, old.decode_generation + 1).unwrap();
        suffix(&mut d, &oracle, late, name);
    }
}

#[test]
fn d07_impossible_countless_interval_is_terminal_before_pcm() {
    let bytes = case_bytes(&named_case("mp3-r44100-c2-cbr-xing-countless-lame-t3566.mp3"));
    let first = mp3_header(&bytes[..4]).unwrap().0;
    let next = mp3_header(&bytes[first..first + 4]).unwrap().0;
    let bytes = Arc::new(bytes[..first + next].to_vec());
    let mut d = Decoder::open(source(&bytes), Cancellation::default(), segment()).unwrap();
    let mut pcm = [-9876.5f32; 128];
    assert!(matches!(
        d.read(d.segment(), Output::F32(&mut pcm)),
        Err(Error::Invalid("MP3 trim exceeds coded extent"))
    ));
    assert!(pcm.iter().all(|v| *v == -9876.5));
    assert!(matches!(
        d.read(d.segment(), Output::F32(&mut pcm)),
        Err(Error::Failed)
    ));
    assert!(matches!(d.seek(d.segment(), 0, 2), Err(Error::Failed)));
}

struct Traced {
    bytes: Arc<Vec<u8>>,
    armed: Arc<std::sync::atomic::AtomicBool>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    retired: Arc<std::sync::atomic::AtomicUsize>,
    mode: u8,
}
impl Drop for Traced {
    fn drop(&mut self) {
        self.retired
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}
impl AdmittedSource for Traced {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"d07-original-traced-owner".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        cancel.check()?;
        if self.armed.load(std::sync::atomic::Ordering::SeqCst) {
            if self.mode != 0 {
                cancel.request();
            }
            if self.mode != 1 {
                return Err(io::Error::from_raw_os_error(5));
            }
            return cancel.check();
        }
        out.copy_from_slice(
            self.bytes
                .get(at as usize..at as usize + out.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
#[test]
fn d07_failed_tail_seek_preserves_completed_io_cancel_and_original_retirement() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let bytes = Arc::new(case_bytes(&named_case(
        "mp3-r11025-c2-cbr-xing-countless-lame-t3566.mp3",
    )));
    for mode in 0..3 {
        let armed = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let retired = Arc::new(AtomicUsize::new(0));
        let input = Traced {
            bytes: bytes.clone(),
            armed: armed.clone(),
            calls: calls.clone(),
            retired: retired.clone(),
            mode,
        };
        let mut d = Decoder::open(Box::new(input), Cancellation::default(), segment()).unwrap();
        let mut pcm = [-9876.5f32; 128];
        assert!(matches!(
            d.read(d.segment(), Output::F32(&mut pcm)).unwrap(),
            Read::Chunk(_)
        ));
        let old = d.segment();
        let old_position = d.position();
        armed.store(true, Ordering::SeqCst);
        let error = d.seek(old, 0, old.decode_generation + 1).unwrap_err();
        assert!(if mode == 1 {
            matches!(error, Error::Canceled)
        } else {
            matches!(error,Error::Io(e) if e.raw_os_error()==Some(5))
        });
        assert_eq!(d.segment(), old);
        assert_eq!(d.position(), old_position);
        let after = calls.load(Ordering::SeqCst);
        pcm.fill(-9876.5);
        assert!(matches!(
            d.read(old, Output::F32(&mut pcm)),
            Err(Error::Failed)
        ));
        assert!(pcm.iter().all(|v| *v == -9876.5));
        assert!(matches!(
            d.seek(old, 0, old.decode_generation + 1),
            Err(Error::Failed)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), after);
        assert_eq!(retired.load(Ordering::SeqCst), 0);
        drop(d);
        assert_eq!(retired.load(Ordering::SeqCst), 1);
    }
}
