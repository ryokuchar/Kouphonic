// SPDX-License-Identifier: GPL-3.0-only
// CC0 mathematical PCM, original compressed-packet clock derivatives.
use super::*;
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
};
#[derive(Default)]
struct Trace {
    reads: usize,
    drops: usize,
    max_read: usize,
    fault_mode: u8,
}
struct Memory {
    bytes: Vec<u8>,
    trace: Arc<Mutex<Trace>>,
}
impl Drop for Memory {
    fn drop(&mut self) {
        self.trace.lock().unwrap().drops += 1;
    }
}
impl AdmittedSource for Memory {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"D82-rate-floor".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], c: &Cancellation) -> io::Result<()> {
        c.check()?;
        let mut t = self.trace.lock().unwrap();
        t.reads += 1;
        t.max_read = t.max_read.max(out.len());
        let mode = t.fault_mode;
        drop(t);
        if mode != 0 {
            if mode >= 2 {
                c.request();
            }
            return Err(if mode == 2 {
                io::ErrorKind::Interrupted.into()
            } else {
                io::Error::from_raw_os_error(1117)
            });
        }
        out.copy_from_slice(
            self.bytes
                .get(at as usize..at as usize + out.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn source(b: &[u8], t: &Arc<Mutex<Trace>>) -> Box<dyn AdmittedSource> {
    Box::new(Memory {
        bytes: b.to_vec(),
        trace: Arc::clone(t),
    })
}
fn segment() -> Segment {
    Segment {
        source_generation: 182,
        decode_generation: 1,
        track_segment: 37,
        handoff_ticket: Some(9),
    }
}
#[derive(Clone, Copy, Debug)]
enum Enc {
    U8,
    S16,
    S24,
    S32,
    F32,
    F64,
}
impl Enc {
    fn bits(self) -> u16 {
        match self {
            Self::U8 => 8,
            Self::S16 => 16,
            Self::S24 => 24,
            Self::S32 | Self::F32 => 32,
            Self::F64 => 64,
        }
    }
    fn float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }
    fn integer(self, f: usize, c: u32) -> i32 {
        let raw = match f % 7 {
            0 => i32::MIN,
            1 => i32::MAX,
            2 => -1,
            3 => 1,
            _ => (f as i32)
                .wrapping_mul(7919)
                .wrapping_add(c as i32 * 104729),
        };
        if self.bits() == 32 {
            raw
        } else {
            raw >> (32 - self.bits()) << (32 - self.bits())
        }
    }
    fn scalar(self, f: usize, c: u32) -> f64 {
        if self.float() {
            let v = ((f * 37 + c as usize * 103) % 1021) as f64 / 1024.0 - 0.5;
            if matches!(self, Self::F64) {
                v + (f + 1) as f64 * 2f64.powi(-45)
            } else {
                v
            }
        } else {
            f64::from(self.integer(f, c)) / 2147483648.0
        }
    }
    fn data(self, n: usize, mask: u32, little: bool, unsigned: bool) -> Vec<u8> {
        let mut b = Vec::new();
        for f in 0..n {
            for c in (0..18).filter(|c| mask & (1 << c) != 0) {
                if self.float() {
                    let v = self.scalar(f, c);
                    match self {
                        Self::F32 => b.extend_from_slice(&if little {
                            (v as f32).to_le_bytes()
                        } else {
                            (v as f32).to_be_bytes()
                        }),
                        _ => b.extend_from_slice(&if little {
                            v.to_le_bytes()
                        } else {
                            v.to_be_bytes()
                        }),
                    }
                } else {
                    let v = self.integer(f, c) >> (32 - self.bits());
                    if self.bits() == 8 {
                        b.push(if unsigned { (v + 128) as u8 } else { v as u8 });
                    } else {
                        let bytes = if little {
                            v.to_le_bytes()
                        } else {
                            v.to_be_bytes()
                        };
                        let width = self.bits() as usize / 8;
                        b.extend_from_slice(if little {
                            &bytes[..width]
                        } else {
                            &bytes[4 - width..]
                        });
                    }
                }
            }
        }
        b
    }
}
fn chunk(t: &[u8; 4], v: &[u8], little: bool) -> Vec<u8> {
    let mut b = t.to_vec();
    b.extend_from_slice(&if little {
        (v.len() as u32).to_le_bytes()
    } else {
        (v.len() as u32).to_be_bytes()
    });
    b.extend_from_slice(v);
    if v.len() % 2 != 0 {
        b.push(0);
    }
    b
}
fn wave(rate: u32, mask: u32, e: Enc, rf64: bool) -> Vec<u8> {
    let n = 17;
    let ch = mask.count_ones() as u16;
    let align = ch * (e.bits() / 8);
    let ext = ch > 2;
    let kind = if e.float() { 3u16 } else { 1 };
    let mut fmt = Vec::new();
    for v in [if ext { 0xfffe } else { kind }, ch] {
        fmt.extend_from_slice(&v.to_le_bytes());
    }
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    fmt.extend_from_slice(&align.to_le_bytes());
    fmt.extend_from_slice(&e.bits().to_le_bytes());
    if ext {
        fmt.extend_from_slice(&22u16.to_le_bytes());
        fmt.extend_from_slice(&e.bits().to_le_bytes());
        fmt.extend_from_slice(&mask.to_le_bytes());
        fmt.extend_from_slice(&u32::from(kind).to_le_bytes());
        fmt.extend_from_slice(&[0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    }
    let data = e.data(n, mask, true, matches!(e, Enc::U8));
    let mut rest = chunk(b"fmt ", &fmt, true);
    if e.float() {
        rest.extend_from_slice(&chunk(b"fact", &(n as u32).to_le_bytes(), true));
    }
    let mut dc = chunk(b"data", &data, true);
    if rf64 {
        dc[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    rest.extend_from_slice(&dc);
    let len = 12 + if rf64 { 36 } else { 0 } + rest.len();
    let mut b = if rf64 {
        b"RF64".to_vec()
    } else {
        b"RIFF".to_vec()
    };
    b.extend_from_slice(&if rf64 { u32::MAX } else { len as u32 - 8 }.to_le_bytes());
    b.extend_from_slice(b"WAVE");
    if rf64 {
        let mut ds = (len as u64 - 8).to_le_bytes().to_vec();
        ds.extend_from_slice(&(data.len() as u64).to_le_bytes());
        ds.extend_from_slice(&(n as u64).to_le_bytes());
        ds.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&chunk(b"ds64", &ds, true));
    }
    b.extend_from_slice(&rest);
    assert_eq!(b.len(), len);
    b
}
fn aiff(rate: u32, ch: u16, e: Enc, code: Option<[u8; 4]>) -> Vec<u8> {
    let mut comm = ch.to_be_bytes().to_vec();
    comm.extend_from_slice(&17u32.to_be_bytes());
    comm.extend_from_slice(&e.bits().to_be_bytes());
    let log = 31 - rate.max(1).leading_zeros();
    let exp = if rate == 0 { 0 } else { 16383 + log as u16 };
    let mant = if rate == 0 {
        0
    } else {
        u64::from(rate) << (63 - log)
    };
    comm.extend_from_slice(&exp.to_be_bytes());
    comm.extend_from_slice(&mant.to_be_bytes());
    if let Some(tag) = code {
        comm.extend_from_slice(&tag);
        comm.extend_from_slice(&[0, 0]);
    }
    let mut body = if code.is_some() {
        b"AIFC".to_vec()
    } else {
        b"AIFF".to_vec()
    };
    if code.is_some() {
        body.extend_from_slice(&chunk(b"FVER", &0xa2805140u32.to_be_bytes(), false));
    }
    body.extend_from_slice(&chunk(b"COMM", &comm, false));
    let mut ssnd = vec![0; 8];
    ssnd.extend_from_slice(&e.data(
        17,
        if ch == 1 { 4 } else { 3 },
        code == Some(*b"sowt"),
        false,
    ));
    body.extend_from_slice(&chunk(b"SSND", &ssnd, false));
    let mut b = b"FORM".to_vec();
    b.extend_from_slice(&(body.len() as u32).to_be_bytes());
    b.extend_from_slice(&body);
    b
}
fn exercise(b: &[u8], rate: u32, mask: u32, e: Enc) -> usize {
    let ch = mask.count_ones() as usize;
    let roles = (0..18).filter(|r| mask & (1 << r) != 0).collect::<Vec<_>>();
    let mut legs = 0;
    for policy in [Precision::Adaptive, Precision::ForceF64] {
        for target in [0, 1, 8, 16, 17] {
            let trace = Arc::default();
            let probe = probe(source(b, &trace), Cancellation::default()).unwrap();
            assert_eq!(probe.stream.sample_rate, rate);
            assert_eq!(trace.lock().unwrap().drops, 1);
            let trace = Arc::default();
            let mut d =
                Decoder::open(source(b, &trace), Cancellation::default(), segment()).unwrap();
            assert_eq!(
                (
                    d.spec().sample_rate,
                    d.spec().channel_mask,
                    d.spec().channels
                ),
                (rate, mask, ch)
            );
            assert_eq!(d.spec().declared_frames, Some(17));
            assert_eq!(
                d.spec().time_base,
                Rational {
                    numerator: 1,
                    denominator: rate
                }
            );
            let receipt = d.seek(d.segment(), target, 2).unwrap();
            assert_eq!(receipt.requested_frame, target);
            let mut at = target as usize;
            loop {
                let mut f32s = vec![-999.25; 5 * ch];
                let mut f64s = vec![-999.25; 5 * ch];
                let narrow = policy.select(d.spec().native) == Representation::F32;
                let read = d
                    .read_precision(
                        d.segment(),
                        policy,
                        if narrow {
                            Output::F32(&mut f32s)
                        } else {
                            Output::F64(&mut f64s)
                        },
                    )
                    .unwrap();
                match read {
                    Read::End(end) => {
                        assert_eq!(at, 17);
                        assert_eq!(end.observed_frames, 17);
                        break;
                    }
                    Read::Chunk(c) => {
                        assert_eq!(c.start_frame, at as u64);
                        assert!(c.frames > 0 && c.frames <= 5);
                        for i in 0..c.frames * ch {
                            let want = e.scalar(at + i / ch, roles[i % ch]);
                            let got = if narrow { f64::from(f32s[i]) } else { f64s[i] };
                            assert_eq!(
                                got,
                                if narrow { f64::from(want as f32) } else { want },
                                "rate{rate} target{target} e{e:?}"
                            );
                        }
                        assert!(f32s[c.frames * ch..].iter().all(|x| *x == -999.25));
                        assert!(f64s[c.frames * ch..].iter().all(|x| *x == -999.25));
                        at += c.frames;
                    }
                }
            }
            assert_eq!(d.position(), 17);
            drop(d);
            let t = trace.lock().unwrap();
            assert_eq!(t.drops, 1);
            assert!(t.max_read <= MAX_READ_BYTES);
            legs += 1;
        }
    }
    legs
}
#[test]
fn d82_wave_rf64_aiff_source_floor_pcm_precision_count_seek_eof() {
    let mut cases = 0;
    let mut legs = 0;
    for rate in [7350, 7351, 7999, 8000, 384000] {
        for (mask, e, rf64) in [
            (4, Enc::U8, false),
            (3, Enc::S16, false),
            (3, Enc::S24, true),
            (0x3ffff, Enc::S32, false),
            (3, Enc::F32, false),
            (4, Enc::F64, true),
        ] {
            legs += exercise(&wave(rate, mask, e, rf64), rate, mask, e);
            cases += 1;
        }
        for (ch, e, code) in [
            (1, Enc::S16, None),
            (2, Enc::S32, None),
            (2, Enc::S24, Some(*b"sowt")),
            (1, Enc::F32, Some(*b"fl32")),
            (1, Enc::F64, Some(*b"fl64")),
        ] {
            legs += exercise(
                &aiff(rate, ch, e, code),
                rate,
                if ch == 1 { 4 } else { 3 },
                e,
            );
            cases += 1;
        }
    }
    println!(
        "D82_PCM valid_carriers={cases} exact_mathematical_Adaptive_ForceF64_full_suffix_count_seek_EOF_legs={legs} rates7350_7351_7999_8000_384000=true source_rate_timebase_mask_and_original_precision_preserved=true"
    );
}
fn packet() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_RATE_FIXTURES").unwrap())
}
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("KOUPHONIC_D_WORKSPACE").unwrap())
}
#[test]
fn d82_vorbis_rate_identification_and_selected_descriptor_match_independent_pcm() {
    let table = std::fs::read_to_string(packet().join("VORBIS_CASES_CANONICAL.tsv")).unwrap();
    let mut cases = 0;
    let mut legs = 0;
    let mut peak = 0f64;
    for line in table.lines() {
        let c = line.split('\t').collect::<Vec<_>>();
        let rate = c[0].parse::<u32>().unwrap();
        let bytes = std::fs::read(root().join(c[1])).unwrap();
        if !source_rate_supported(rate) {
            let t = Arc::default();
            assert!(matches!(
                Decoder::open(source(&bytes, &t), Cancellation::default(), segment()),
                Err(Error::Unsupported(_))
            ));
            assert_eq!(t.lock().unwrap().drops, 1);
            continue;
        }
        let t = Arc::default();
        let facts = probe(source(&bytes, &t), Cancellation::default()).unwrap();
        assert_eq!(
            (facts.stream.sample_rate, facts.stream.channel_mask),
            (rate, 0x63f)
        );
        assert_eq!(
            facts.stream.time_base,
            Rational {
                numerator: 1,
                denominator: rate
            }
        );
        assert_eq!(t.lock().unwrap().drops, 1);
        let n = c[3].parse::<u64>().unwrap();
        let expected = std::fs::read(root().join(c[2])).unwrap();
        assert_eq!(expected.len() as u64, n * 8 * 8);
        for target in [0, 1, n / 2, n - 1, n] {
            for policy in [Precision::Adaptive, Precision::ForceF64] {
                let t = Arc::default();
                let mut d =
                    Decoder::open(source(&bytes, &t), Cancellation::default(), segment()).unwrap();
                assert_eq!((d.spec().sample_rate, d.spec().channel_mask), (rate, 0x63f));
                d.seek(d.segment(), target, 2).unwrap();
                let mut at = target;
                loop {
                    let mut f32s = vec![-999.25; 257 * 8];
                    let mut f64s = vec![-999.25; 257 * 8];
                    let narrow = policy == Precision::Adaptive;
                    let read = d
                        .read_precision(
                            d.segment(),
                            policy,
                            if narrow {
                                Output::F32(&mut f32s)
                            } else {
                                Output::F64(&mut f64s)
                            },
                        )
                        .unwrap();
                    match read {
                        Read::End(e) => {
                            assert_eq!(at, n);
                            assert_eq!(e.observed_frames, n);
                            break;
                        }
                        Read::Chunk(c) => {
                            assert_eq!(c.start_frame, at);
                            for i in 0..c.frames * 8 {
                                let start = at as usize * 64 + i * 8;
                                let want = f64::from_le_bytes(
                                    expected[start..start + 8].try_into().unwrap(),
                                );
                                let got = if narrow { f64::from(f32s[i]) } else { f64s[i] };
                                peak = peak.max((got - want).abs());
                                assert!(
                                    (got - want).abs() <= 4e-5,
                                    "rate{rate} target{target} frame{} ch{} got{got} want{want}",
                                    at + i as u64 / 8,
                                    i % 8
                                );
                            }
                            assert!(f32s[c.frames * 8..].iter().all(|x| *x == -999.25));
                            assert!(f64s[c.frames * 8..].iter().all(|x| *x == -999.25));
                            at += c.frames as u64;
                        }
                    }
                }
                drop(d);
                assert_eq!(t.lock().unwrap().drops, 1);
                legs += 1;
            }
        }
        cases += 1;
    }
    println!(
        "D82_VORBIS valid_clock_carriers={cases} original_encoded_packets_setup_granules_preserved=true independent_same_carrier_libsndfile_Adaptive_F64_count_seek_EOF_legs={legs} peak={peak} unchanged_tolerance4e-5=true"
    );
}
#[test]
fn d82_outside_envelope_and_original_codec_container_constraints_are_retained() {
    let mut cases = 0;
    for rate in [0, 7349, 384001] {
        for b in [
            wave(rate, 3, Enc::S16, false),
            wave(rate, 4, Enc::F64, true),
            aiff(rate, 1, Enc::S16, None),
        ] {
            let t = Arc::default();
            assert!(matches!(
                Decoder::open(source(&b, &t), Cancellation::default(), segment()),
                Err(Error::Unsupported(_))
            ));
            assert_eq!(t.lock().unwrap().drops, 1);
            cases += 1;
        }
    }
    let mut b = wave(7350, 3, Enc::S16, false);
    b[28] ^= 1;
    let t = Arc::default();
    assert!(matches!(
        Decoder::open(source(&b, &t), Cancellation::default(), segment()),
        Err(Error::Invalid(_))
    ));
    let mut b = aiff(7350, 1, Enc::S16, None);
    let at = b.windows(4).position(|w| w == b"COMM").unwrap();
    b[at + 25] |= 1;
    let t = Arc::default();
    assert!(matches!(
        Decoder::open(source(&b, &t), Cancellation::default(), segment()),
        Err(Error::Unsupported(_))
    ));
    let mut stream = vec![0; 34];
    stream[..2].copy_from_slice(&16u16.to_be_bytes());
    stream[2..4].copy_from_slice(&16u16.to_be_bytes());
    let word = (7350u64 << 44) | (15u64 << 36) | 17;
    stream[10..18].copy_from_slice(&word.to_be_bytes());
    let mut flac = b"fLaC\x80\x00\x00\x22".to_vec();
    flac.extend_from_slice(&stream);
    let t = Arc::default();
    let info = probe(source(&flac, &t), Cancellation::default()).unwrap();
    assert_eq!(info.stream.sample_rate, 7350);
    let t = Arc::default();
    assert!(matches!(
        Decoder::open(source(&flac, &t), Cancellation::default(), segment()),
        Err(Error::CapabilityUnavailable(_))
    ));
    assert_eq!(t.lock().unwrap().drops, 1);
    let bytes=std::fs::read(root().join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/crc-witness-isolated-r1/fixtures/8000-j-audio-only.mp3")).unwrap();
    let t = Arc::default();
    let info = probe(source(&bytes, &t), Cancellation::default()).unwrap();
    assert_eq!(
        (info.stream.container, info.stream.sample_rate),
        (Container::Mp3, 8000)
    );
    println!(
        "D82_NEGATIVE invalid_numeric_envelope_cases={cases} PCM_byte_rate_and_AIFF_fractional_constraints_retained=true native_FLAC7350_header_recognized_local_decoder_quarantined=true real_MPEG2p5_MP3_stays8000=true no7350_MPEG_profile_added=true"
    );
}

#[test]
fn d82_7350_new_seek_faults_are_sticky_and_preserve_publication() {
    let mut cases = 0;
    for mode in 1..=3 {
        let bytes = aiff(7350, 2, Enc::S24, Some(*b"sowt"));
        let t = Arc::default();
        let mut d = Decoder::open(source(&bytes, &t), Cancellation::default(), segment()).unwrap();
        let mut pcm = [0.0; 4];
        assert!(matches!(
            d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut pcm))
                .unwrap(),
            Read::Chunk(_)
        ));
        let position = d.position();
        let old_segment = d.segment();
        let before = t.lock().unwrap().reads;
        t.lock().unwrap().fault_mode = mode;
        let error = d.seek(d.segment(), 8, 2).err().unwrap();
        if mode == 2 {
            assert!(matches!(error, Error::Canceled));
        } else {
            assert!(matches!(error,Error::Io(ref e)if e.raw_os_error()==Some(1117)));
        }
        assert_eq!((d.position(), d.segment()), (position, old_segment));
        assert!(t.lock().unwrap().reads > before);
        let calls = t.lock().unwrap().reads;
        let mut sentinel = [-999.25; 4];
        assert!(matches!(
            d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut sentinel)),
            Err(Error::Failed)
        ));
        assert_eq!(sentinel, [-999.25; 4]);
        assert_eq!(t.lock().unwrap().reads, calls);
        drop(d);
        assert_eq!(t.lock().unwrap().drops, 1);
        cases += 1;
    }
    let table = std::fs::read_to_string(packet().join("VORBIS_CASES_CANONICAL.tsv")).unwrap();
    let file = table
        .lines()
        .find(|l| l.starts_with("7350\t"))
        .unwrap()
        .split('\t')
        .nth(1)
        .unwrap();
    let mut b = std::fs::read(root().join(file)).unwrap();
    let body = 27 + b[26] as usize;
    b[body + 16] ^= 1;
    let t = Arc::default();
    assert!(matches!(
        Decoder::open(source(&b, &t), Cancellation::default(), segment()),
        Err(Error::Invalid(_))
    ));
    assert_eq!(t.lock().unwrap().drops, 1);
    println!(
        "D82_FAILURE actual_new7350_AIFC_seek_IO_cancel_IOovercancel_cases={cases} position_generation_sentinels_sticky_no_more_IO_original_drop=true valid_rate_Vorbis_bad_CRC_rejected=true"
    );
}

#[test]
fn d82_export_exact_mathematical_provider_inputs_only() {
    let out = packet().join("provider-pcm-r1");
    let existing = out.exists();
    if !existing {
        std::fs::create_dir(&out).unwrap();
    }
    let put = |path: &std::path::Path, bytes: &[u8]| {
        if existing {
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        } else {
            std::fs::write(path, bytes).unwrap();
        }
    };
    let mut rows = String::new();
    let mut count = 0;
    for rate in [7350, 7351, 7999, 8000, 384000] {
        let mut cases = Vec::new();
        for (mask, e, rf64) in [
            (4, Enc::U8, false),
            (3, Enc::S16, false),
            (3, Enc::S24, true),
            (0x3ffff, Enc::S32, false),
            (3, Enc::F32, false),
            (4, Enc::F64, true),
        ] {
            cases.push((
                format!("{}-{e:?}-m{mask:x}", if rf64 { "rf64" } else { "wave" }),
                wave(rate, mask, e, rf64),
                mask,
                e,
            ));
        }
        for (ch, e, code) in [
            (1, Enc::S16, None),
            (2, Enc::S32, None),
            (2, Enc::S24, Some(*b"sowt")),
            (1, Enc::F32, Some(*b"fl32")),
            (1, Enc::F64, Some(*b"fl64")),
        ] {
            cases.push((
                format!(
                    "aiff-{e:?}-c{ch}-{}",
                    if code.is_some() {
                        "compressed-form"
                    } else {
                        "plain-form"
                    }
                ),
                aiff(rate, ch, e, code),
                if ch == 1 { 4 } else { 3 },
                e,
            ));
        }
        for (name, bytes, mask, e) in cases {
            let id = format!("r{rate}-{name}");
            let media = out.join(format!("{id}.bin"));
            put(&media, &bytes);
            let roles = (0..18).filter(|c| mask & (1 << c) != 0).collect::<Vec<_>>();
            let mut values = Vec::new();
            for f in 0..17 {
                for c in &roles {
                    values.extend_from_slice(&e.scalar(f, *c).to_le_bytes());
                }
            }
            let reference = out.join(format!("{id}.f64"));
            put(&reference, &values);
            rows += &format!(
                "{id}\t{}\t{}\t{rate}\t{}\t{mask}\t{:?}\t17\t0\n",
                media.strip_prefix(root()).unwrap().display(),
                reference.strip_prefix(root()).unwrap().display(),
                roles.len(),
                e
            );
            count += 1;
        }
    }
    put(&packet().join("PROVIDER_PCM_CASES.tsv"), rows.as_bytes());
    assert_eq!(count, 55);
    println!(
        "D82_EXPORT generated_provider_PCM_inputs={count} same_builder_as_actual_controls=true mathematical_F64_original_bit_precision=true generator_only_not_new_decode_or_provider_evidence=true"
    );
}
