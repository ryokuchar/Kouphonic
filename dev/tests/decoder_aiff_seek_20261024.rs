// GPL-3.0-only. Procedural AIFF/AIFC fixtures and independent absolute PCM formula.
use kouphonic_decoder_core::*;
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Clone, Copy, Debug)]
enum Carrier {
    Aiff,
    None,
    Sowt,
}
#[derive(Clone)]
struct Fixture {
    pieces: Vec<(u64, Vec<u8>)>,
    audio_at: u64,
    audio_bytes: u64,
    length: u64,
    comm_at: u64,
    ssnd_at: u64,
    total: u64,
    bits: u8,
    channels: usize,
    rate: u32,
    carrier: Carrier,
}
fn chunk(bytes: &mut Vec<u8>, tag: &[u8; 4], body: &[u8]) {
    bytes.extend(tag);
    bytes.extend((body.len() as u32).to_be_bytes());
    bytes.extend(body);
    if body.len() & 1 != 0 {
        bytes.push(0);
    }
}
impl Fixture {
    fn new(
        carrier: Carrier,
        bits: u8,
        channels: usize,
        rate: u32,
        total: u64,
        skip: u32,
        gap: u32,
    ) -> Self {
        let aifc = !matches!(carrier, Carrier::Aiff);
        let mut prefix = b"FORM\0\0\0\0".to_vec();
        prefix.extend(if aifc { b"AIFC" } else { b"AIFF" });
        if aifc {
            chunk(&mut prefix, b"FVER", &[0xa2, 0x80, 0x51, 0x40]);
        }
        chunk(&mut prefix, b"ANNO", b"odd");
        let comm_at = prefix.len() as u64 + 8;
        let mut comm = (channels as u16).to_be_bytes().to_vec();
        comm.extend(u32::try_from(total).unwrap().to_be_bytes());
        comm.extend(u16::from(bits).to_be_bytes());
        let log = 31 - rate.leading_zeros();
        comm.extend((16383 + log as u16).to_be_bytes());
        comm.extend((u64::from(rate) << (63 - log)).to_be_bytes());
        if aifc {
            comm.extend(if matches!(carrier, Carrier::Sowt) {
                b"sowt"
            } else {
                b"NONE"
            });
            comm.extend([0, 0]);
        }
        chunk(&mut prefix, b"COMM", &comm);
        if gap != 0 {
            prefix.extend(b"JUNK");
            prefix.extend(gap.to_be_bytes());
        }
        let ssnd_at = prefix.len() as u64 + u64::from(gap) + u64::from(gap & 1);
        let audio_bytes = total * channels as u64 * u64::from(bits / 8);
        let sound_len = u64::from(skip) + audio_bytes + 8;
        let mut ssnd = b"SSND".to_vec();
        ssnd.extend(u32::try_from(sound_len).unwrap().to_be_bytes());
        ssnd.extend(skip.to_be_bytes());
        ssnd.extend(0u32.to_be_bytes());
        let audio_at = ssnd_at + ssnd.len() as u64 + u64::from(skip);
        let tail_at = audio_at + audio_bytes + (sound_len & 1);
        let mut tail = Vec::new();
        chunk(&mut tail, b"ANNO", b"end");
        let length = tail_at + tail.len() as u64;
        prefix[4..8].copy_from_slice(&u32::try_from(length - 8).unwrap().to_be_bytes());
        Self {
            pieces: vec![(0, prefix), (ssnd_at, ssnd), (tail_at, tail)],
            audio_at,
            audio_bytes,
            length,
            comm_at,
            ssnd_at,
            total,
            bits,
            channels,
            rate,
            carrier,
        }
    }
    fn patch(&mut self, at: u64, bytes: &[u8]) {
        self.pieces.push((at, bytes.to_vec()));
    }
    fn byte(&self, at: u64) -> u8 {
        if let Some((start, data)) = self
            .pieces
            .iter()
            .rev()
            .find(|(start, bytes)| at >= *start && at - *start < bytes.len() as u64)
        {
            return data[(at - start) as usize];
        }
        if (self.audio_at..self.audio_at + self.audio_bytes).contains(&at) {
            let local = at - self.audio_at;
            let width = u64::from(self.bits / 8);
            let sample = local / width;
            let frame = sample / self.channels as u64;
            let channel = (sample % self.channels as u64) as usize;
            let value = original(frame, channel, self.bits);
            let byte = (local % width) as usize;
            if matches!(self.carrier, Carrier::Sowt) {
                value.to_le_bytes()[byte]
            } else {
                value.to_be_bytes()[4 - width as usize + byte]
            }
        } else {
            0
        }
    }
}
// Independent sample-domain oracle: no byte offsets or production packing helpers.
fn original(frame: u64, channel: usize, bits: u8) -> i32 {
    let half = 1i64 << (bits - 1);
    match (frame + channel as u64 * 7) % 31 {
        0 => 0,
        1 => -half as i32,
        2 => (half - 1) as i32,
        3 => 1,
        4 => -1,
        _ => {
            (((frame.wrapping_mul(1_664_525) ^ (channel as u64 * 1_013_904_223 + 137))
                & ((1u64 << bits) - 1)) as i64
                - half) as i32
        }
    }
}
#[derive(Clone, Copy, Debug)]
enum Failure {
    Io,
    Cancel,
    SuccessCancel,
    IoCancel,
    Interrupted,
    ShortCancel,
}
#[derive(Default)]
struct Stats {
    calls: usize,
    bytes: u64,
    audio_bytes: u64,
    padding_bytes: u64,
    min_audio: Option<u64>,
    largest: usize,
    trigger_call: Option<usize>,
    fail_audio: Option<Failure>,
    fail_call: Option<Failure>,
    patch: Option<(u64, Vec<u8>)>,
}
struct Source {
    fixture: Fixture,
    stats: Arc<Mutex<Stats>>,
    drops: Arc<AtomicUsize>,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"procedural-aiff-seek-v1".to_vec(),
            size: self.fixture.length,
            modification_ns: 41,
        }
    }
    fn byte_len(&self) -> u64 {
        self.fixture.length
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        assert!(out.len() <= MAX_READ_BYTES);
        let mut s = self.stats.lock().unwrap();
        s.calls += 1;
        s.bytes += out.len() as u64;
        s.largest = s.largest.max(out.len());
        let end = at
            .checked_add(out.len() as u64)
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        if end > self.fixture.length {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let audio_start = at.max(self.fixture.audio_at);
        let audio_end = end.min(self.fixture.audio_at + self.fixture.audio_bytes);
        let audio = audio_start < audio_end;
        if audio {
            s.audio_bytes += audio_end - audio_start;
            s.min_audio = Some(s.min_audio.map_or(audio_start, |n| n.min(audio_start)));
        }
        let padding_start = at.max(self.fixture.ssnd_at + 16);
        let padding_end = end.min(self.fixture.audio_at);
        if padding_start < padding_end {
            s.padding_bytes += padding_end - padding_start;
        }
        let failure = if s.trigger_call == Some(s.calls) {
            s.fail_call
        } else if audio {
            s.fail_audio
        } else {
            None
        };
        if matches!(
            failure,
            Some(
                Failure::Cancel | Failure::SuccessCancel | Failure::IoCancel | Failure::ShortCancel
            )
        ) {
            cancel.request();
        }
        match failure {
            Some(Failure::Io | Failure::IoCancel) => return Err(io::Error::from_raw_os_error(5)),
            Some(Failure::Cancel) => return cancel.check(),
            Some(Failure::Interrupted) => return Err(io::ErrorKind::Interrupted.into()),
            Some(Failure::ShortCancel) => {
                let half = out.len() / 2;
                out[..half].fill(0x91);
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            _ => {}
        }
        for (i, byte) in out.iter_mut().enumerate() {
            let pos = at + i as u64;
            *byte = self.fixture.byte(pos);
            if let Some((offset, bytes)) = &s.patch
                && pos >= *offset
                && pos - offset < bytes.len() as u64
            {
                *byte = bytes[(pos - offset) as usize];
            }
        }
        Ok(())
    }
}
fn segment() -> Segment {
    Segment {
        source_generation: 7,
        decode_generation: 11,
        track_segment: 13,
        handoff_ticket: Some(17),
    }
}
fn open(f: &Fixture) -> (Decoder, Arc<Mutex<Stats>>, Arc<AtomicUsize>, Cancellation) {
    let stats = Arc::new(Mutex::new(Stats::default()));
    let drops = Arc::new(AtomicUsize::new(0));
    let cancel = Cancellation::default();
    let d = Decoder::open(
        Box::new(Source {
            fixture: f.clone(),
            stats: stats.clone(),
            drops: drops.clone(),
        }),
        cancel.clone(),
        segment(),
    )
    .unwrap();
    assert_eq!(d.spec().container, Container::Aiff);
    assert_eq!(d.spec().sample_rate, f.rate);
    assert_eq!(d.spec().channel_mask, if f.channels == 1 { 4 } else { 3 });
    assert_eq!(
        d.spec().native,
        NativeEncoding::Integer {
            signed: true,
            container_bits: f.bits,
            valid_bits: f.bits
        }
    );
    assert_eq!(d.spec().trim, Trim::NoDelayOrPadding);
    (d, stats, drops, cancel)
}
fn suffix(d: &mut Decoder, f: &Fixture, start: u64, limit: u64, wide: bool) {
    let count = (f.total - start).min(limit);
    let mut got = 0;
    for turn in 0..20_000 {
        if got == count {
            break;
        }
        let cap = [1, 2, 7, 511, 512, 513][turn % 6].min((count - got) as usize);
        let mut ints = vec![0x5a5a5a5a; cap * f.channels];
        let mut floats = vec![f64::NAN; cap * f.channels];
        let read = if wide {
            d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut floats))
        } else {
            d.read(d.segment(), Output::I32(&mut ints))
        }
        .unwrap();
        let Read::Chunk(c) = read else {
            panic!("early End");
        };
        assert_eq!(c.start_frame, start + got);
        assert_eq!(c.segment, d.segment());
        assert_eq!(c.stream_id, 0);
        assert_eq!(c.spec_revision, 1);
        assert!(c.frames > 0 && c.frames <= cap);
        for n in 0..c.frames {
            for ch in 0..f.channels {
                let value = original(start + got + n as u64, ch, f.bits);
                if wide {
                    assert_eq!(
                        floats[n * f.channels + ch],
                        f64::from(value) / (1u64 << (f.bits - 1)) as f64
                    );
                } else {
                    assert_eq!(ints[n * f.channels + ch], value << (32 - f.bits));
                }
            }
        }
        got += c.frames as u64;
    }
    assert_eq!(got, count);
    assert_eq!(d.position(), start + count);
    if start + count == f.total {
        for _ in 0..2 {
            let end = d.read(d.segment(), Output::I32(&mut [0; 2])).unwrap();
            let Read::End(e) = end else {
                panic!("expected actual End");
            };
            assert_eq!(e.observed_frames, f.total);
            assert_eq!(e.segment, d.segment());
            assert_eq!(
                e.verification,
                if start == 0 {
                    Verification::Unavailable
                } else {
                    Verification::NotWholeStreamAfterSeek
                }
            );
        }
    }
}
fn exact_seek(d: &mut Decoder, f: &Fixture, stats: &Mutex<Stats>, target: u64) {
    *stats.lock().unwrap() = Stats::default();
    let old = d.segment();
    let before = d.work();
    let receipt = d.seek(old, target, old.decode_generation + 1).unwrap();
    assert_eq!(receipt.requested_frame, target);
    assert_eq!(receipt.anchor_frame, target.saturating_sub(1));
    assert_eq!(receipt.discarded_frames, u64::from(target != 0));
    assert_eq!(
        receipt.segment,
        Segment {
            decode_generation: old.decode_generation + 1,
            ..old
        }
    );
    assert_eq!(d.position(), target);
    let s = stats.lock().unwrap();
    let align = f.channels as u64 * u64::from(f.bits / 8);
    assert!(
        s.bytes <= MAX_HEADER_BYTES + 1152 * 8,
        "read work {}",
        s.bytes
    );
    assert!(s.audio_bytes <= 1152 * align);
    assert!(s.largest <= MAX_READ_BYTES);
    assert!(s.calls <= 40);
    if let Some(minimum) = s.min_audio {
        assert_eq!(minimum, f.audio_at + target.saturating_sub(1) * align);
    }
    assert_eq!(
        s.bytes,
        d.work().source_view_bytes - before.source_view_bytes
    );
    assert_eq!(d.work().packets - before.packets, u64::from(f.total != 0));
    let calls = s.calls;
    drop(s);
    assert!(matches!(
        d.read(old, Output::I32(&mut [99; 2])),
        Err(Error::StaleGeneration)
    ));
    assert_eq!(stats.lock().unwrap().calls, calls);
}

#[test]
fn long_target_beyond_old_ceiling_is_exact() {
    let f = Fixture::new(Carrier::Aiff, 24, 2, 44100, 12_000_123, 13, 1_000_001);
    let (mut d, stats, drops, _) = open(&f);
    exact_seek(&mut d, &f, &stats, 8_388_609);
    suffix(&mut d, &f, 8_388_609, 4097, false);
    drop(d);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn long_offsets_endian_widths_rates_and_repeated_suffixes() {
    let mut rows = 0;
    for carrier in [Carrier::Aiff, Carrier::None, Carrier::Sowt] {
        for bits in [8, 16, 24, 32] {
            for channels in [1, 2] {
                let rate = [44100, 48000, 96000, 384000][rows % 4];
                let f = Fixture::new(carrier, bits, channels, rate, 12_000_123, 3, 11);
                let (mut d, stats, _, _) = open(&f);
                let byte_edge = 32 * 1024 * 1024 / (channels as u64 * u64::from(bits / 8));
                for target in [
                    0,
                    1,
                    1151,
                    1152,
                    1153,
                    8_388_607,
                    8_388_608,
                    8_388_609,
                    9_000_077,
                    f.total - 1,
                    f.total,
                    73,
                ] {
                    exact_seek(&mut d, &f, &stats, target);
                    suffix(&mut d, &f, target, 1027, bits == 32);
                }
                for target in [byte_edge.saturating_sub(1), byte_edge, byte_edge + 1]
                    .into_iter()
                    .filter(|n| *n <= f.total)
                {
                    exact_seek(&mut d, &f, &stats, target);
                    suffix(&mut d, &f, target, 17, false);
                }
                rows += 1;
            }
        }
    }
    assert_eq!(rows, 24);
    println!("AIFF long carrier/width/channel rows={rows}");
}

#[test]
fn sparse_extent_above_two_gib_keeps_constant_work() {
    let f = Fixture::new(Carrier::Sowt, 32, 2, 48000, 300_000_123, 0, 0);
    assert!(f.length > 2 * 1024 * 1024 * 1024);
    let (mut d, stats, _, _) = open(&f);
    for target in [50_000_123, 270_000_123, f.total - 1027, f.total, 1] {
        exact_seek(&mut d, &f, &stats, target);
        suffix(&mut d, &f, target, 2049, false);
    }
}

#[test]
fn empty_single_frame_and_short_full_suffixes_keep_exact_end_generation() {
    for carrier in [Carrier::Aiff, Carrier::None, Carrier::Sowt] {
        for total in [0, 1, 2307] {
            let f = Fixture::new(carrier, 24, 2, 48000, total, 7, 0);
            let (mut d, stats, _, _) = open(&f);
            for target in [0, total, total.saturating_sub(1), 0] {
                exact_seek(&mut d, &f, &stats, target);
                suffix(&mut d, &f, target, u64::MAX, true);
            }
        }
    }
}

#[test]
fn invalid_target_generation_and_precancel_do_no_source_io() {
    let f = Fixture::new(Carrier::Aiff, 16, 2, 44100, 12_000_123, 0, 0);
    let (mut d, stats, _, cancel) = open(&f);
    exact_seek(&mut d, &f, &stats, 9_000_001);
    let old = d.segment();
    let cursor = d.position();
    let calls = stats.lock().unwrap().calls;
    for target in [f.total + 1, u64::MAX] {
        assert!(matches!(
            d.seek(old, target, old.decode_generation + 1),
            Err(Error::SeekOutOfRange)
        ));
    }
    assert!(matches!(
        d.seek(old, 1, old.decode_generation),
        Err(Error::StaleGeneration)
    ));
    for stale in [
        Segment {
            source_generation: old.source_generation + 1,
            ..old
        },
        Segment {
            decode_generation: old.decode_generation - 1,
            ..old
        },
        Segment {
            track_segment: old.track_segment + 1,
            ..old
        },
        Segment {
            handoff_ticket: None,
            ..old
        },
    ] {
        assert!(matches!(
            d.seek(stale, 1, old.decode_generation + 1),
            Err(Error::StaleGeneration)
        ));
    }
    assert_eq!(d.position(), cursor);
    assert_eq!(d.segment(), old);
    assert_eq!(stats.lock().unwrap().calls, calls);
    suffix(&mut d, &f, cursor, 17, false);
    let calls = stats.lock().unwrap().calls;
    cancel.request();
    assert!(matches!(
        d.seek(old, 1, old.decode_generation + 1),
        Err(Error::Canceled)
    ));
    assert_eq!(stats.lock().unwrap().calls, calls);
}

#[test]
fn reconstruction_io_cancel_and_configuration_failures_are_terminal() {
    let f = Fixture::new(Carrier::None, 24, 2, 48000, 12_000_123, 0, 0);
    for audio in [false, true] {
        for failure in [
            Failure::Io,
            Failure::Cancel,
            Failure::SuccessCancel,
            Failure::IoCancel,
            Failure::Interrupted,
            Failure::ShortCancel,
        ] {
            let (mut d, stats, drops, _) = open(&f);
            suffix(&mut d, &f, 0, 17, false);
            let old = d.segment();
            let pos = d.position();
            *stats.lock().unwrap() = Stats {
                trigger_call: Some(1),
                fail_call: (!audio).then_some(failure),
                fail_audio: audio.then_some(failure),
                ..Stats::default()
            };
            let e = d
                .seek(old, 9_000_001, old.decode_generation + 1)
                .unwrap_err();
            match failure {
                Failure::Io | Failure::IoCancel => {
                    assert!(matches!(e, Error::Io(e) if e.raw_os_error() == Some(5)))
                }
                Failure::Cancel | Failure::SuccessCancel => assert!(matches!(e, Error::Canceled)),
                Failure::Interrupted => {
                    assert!(matches!(e, Error::Io(e) if e.kind() == io::ErrorKind::Interrupted))
                }
                Failure::ShortCancel => {
                    assert!(matches!(e, Error::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof))
                }
            }
            assert_eq!(d.segment(), old);
            assert_eq!(d.position(), pos);
            let calls = stats.lock().unwrap().calls;
            let mut out = [0x5a5a5a5a; 2];
            assert!(matches!(
                d.read(old, Output::I32(&mut out)),
                Err(Error::Failed)
            ));
            assert_eq!(out, [0x5a5a5a5a; 2]);
            assert!(matches!(
                d.seek(old, 0, old.decode_generation + 1),
                Err(Error::Failed)
            ));
            assert_eq!(stats.lock().unwrap().calls, calls);
            drop(d);
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        }
    }
    let (mut d, stats, _, _) = open(&f);
    // Change only the integral sample rate on reconstruction, keeping valid framing.
    *stats.lock().unwrap() = Stats {
        patch: Some((
            f.comm_at + 8,
            vec![0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0],
        )),
        ..Stats::default()
    };
    assert!(matches!(
        d.seek(segment(), 9_000_001, 12),
        Err(Error::ConfigurationChanged)
    ));
    assert_eq!(d.segment(), segment());
    assert_eq!(d.position(), 0);
}

#[test]
fn malformed_chunks_offsets_counts_and_truncation_never_admit() {
    let base = Fixture::new(Carrier::Sowt, 24, 2, 48000, 2307, 0, 0);
    let mut cases = Vec::new();
    for (at, bytes) in [
        (4, u32::MAX.to_be_bytes().to_vec()),
        (base.ssnd_at + 4, u32::MAX.to_be_bytes().to_vec()),
        (base.ssnd_at + 8, u32::MAX.to_be_bytes().to_vec()),
        (base.ssnd_at + 8, 262_145u32.to_be_bytes().to_vec()),
        (base.comm_at + 2, u32::MAX.to_be_bytes().to_vec()),
        (base.comm_at + 2, 2308u32.to_be_bytes().to_vec()),
        (base.comm_at + 18, b"fl32".to_vec()),
        (base.comm_at, 3u16.to_be_bytes().to_vec()),
        (base.comm_at + 8, vec![0xff; 10]),
        (base.comm_at - 4, u32::MAX.to_be_bytes().to_vec()),
    ] {
        let mut f = base.clone();
        f.patch(at, &bytes);
        cases.push(f);
    }
    let mut f = base.clone();
    f.length -= 1;
    cases.push(f);
    let mut f = base.clone();
    f.patch(
        base.ssnd_at + 4,
        (base.audio_bytes as u32 + 7).to_be_bytes().as_slice(),
    );
    cases.push(f);
    let mut f = base.clone();
    f.patch(20, &[0, 0, 0, 0]);
    cases.push(f); // AIFC FVER body.
    for (index, f) in cases.into_iter().enumerate() {
        let stats = Arc::new(Mutex::new(Stats::default()));
        let drops = Arc::new(AtomicUsize::new(0));
        let result = Decoder::open(
            Box::new(Source {
                fixture: f,
                stats: stats.clone(),
                drops: drops.clone(),
            }),
            Cancellation::default(),
            segment(),
        );
        assert!(result.is_err(), "malformed fixture {} admitted", index + 1);
        assert!(stats.lock().unwrap().bytes <= MAX_HEADER_BYTES);
        assert_eq!(stats.lock().unwrap().audio_bytes, 0);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn native_borrow_keeps_canonical_integer_and_new_segment() {
    let mut f = Fixture::new(Carrier::Sowt, 32, 2, 48000, 12_000_123, 0, 0);
    // A one-byte SSND block is a valid alignment without a padding suffix.
    f.patch(f.ssnd_at + 12, &1u32.to_be_bytes());
    let (mut d, stats, _, _) = open(&f);
    let target = 8_388_609;
    exact_seek(&mut d, &f, &stats, target);
    let current = d.segment();
    let result = d
        .with_native(current, 512, |input| {
            assert_eq!(input.chunk.segment, current);
            assert_eq!(input.chunk.start_frame, target);
            let NativePcm::I32(values) = input.samples else {
                panic!("native integer facts changed")
            };
            for n in 0..input.chunk.frames {
                for ch in 0..2 {
                    assert_eq!(values[n * 2 + ch], original(target + n as u64, ch, 32));
                }
            }
        })
        .unwrap();
    assert!(matches!(result, NativeRead::Chunk { .. }));
}

#[test]
fn large_ssnd_skip_and_chunk_count_keep_original_guards() {
    let f = Fixture::new(Carrier::Aiff, 8, 1, 48000, 12_000_123, 262_144, 1_000_001);
    let (mut d, stats, _, _) = open(&f);
    for target in [1, 8_388_609, f.total - 1, f.total] {
        exact_seek(&mut d, &f, &stats, target);
        suffix(&mut d, &f, target, 17, false);
    }
    let mut f = Fixture::new(Carrier::Aiff, 16, 2, 48000, 2307, 0, 0);
    let mut prefix = b"FORM\0\0\0\0AIFF".to_vec();
    // All declared chunks fit source extent; the original traversal cap must win.
    for _ in 0..4097 {
        chunk(&mut prefix, b"JUNK", &[]);
    }
    let gap = prefix.len() as u64 - 12;
    let old = f.pieces[0].1.clone();
    prefix.extend(&old[12..]);
    for (offset, _) in f.pieces.iter_mut().skip(1) {
        *offset += gap;
    }
    f.audio_at += gap;
    f.comm_at += gap;
    f.ssnd_at += gap;
    f.length += gap;
    prefix[4..8].copy_from_slice(&((f.length - 8) as u32).to_be_bytes());
    f.pieces[0].1 = prefix;
    let stats = Arc::new(Mutex::new(Stats::default()));
    let error = Decoder::open(
        Box::new(Source {
            fixture: f,
            stats: stats.clone(),
            drops: Arc::new(AtomicUsize::new(0)),
        }),
        Cancellation::default(),
        segment(),
    )
    .err()
    .unwrap();
    assert!(matches!(error, Error::Limit("AIFF chunks")));
    assert_eq!(stats.lock().unwrap().audio_bytes, 0);
    assert!(stats.lock().unwrap().bytes < MAX_HEADER_BYTES);
}

#[test]
fn opaque_ssnd_offset_is_independent_of_read_budget_for_probe_pcm_seek_eof() {
    for carrier in [Carrier::Aiff, Carrier::None, Carrier::Sowt] {
        for bits in [8, 16, 24, 32] {
            for channels in [1, 2] {
                for skip in [262_143, 262_144, 262_145, 1_048_576, 16_777_217] {
                    let f = Fixture::new(carrier, bits, channels, 48000, 2307, skip, 0);
                    let stats = Arc::new(Mutex::new(Stats::default()));
                    let probe = probe(
                        Box::new(Source {
                            fixture: f.clone(),
                            stats: stats.clone(),
                            drops: Arc::new(AtomicUsize::new(0)),
                        }),
                        Cancellation::default(),
                    )
                    .unwrap();
                    assert_eq!(probe.stream.declared_frames, Some(f.total));
                    assert_eq!(probe.stream.trim, Trim::NoDelayOrPadding);
                    assert_eq!(stats.lock().unwrap().padding_bytes, 0);
                    assert_eq!(stats.lock().unwrap().audio_bytes, 0);
                    let header_work = stats.lock().unwrap().bytes;
                    assert!(header_work < 512);
                    let (mut d, stats, _, _) = open(&f);
                    suffix(&mut d, &f, 0, u64::MAX, bits == 32);
                    assert_eq!(stats.lock().unwrap().padding_bytes, 0);
                    for target in [0, 1, 1151, 1152, 1153, f.total - 1, f.total] {
                        exact_seek(&mut d, &f, &stats, target);
                        suffix(&mut d, &f, target, u64::MAX, bits == 32);
                        assert_eq!(stats.lock().unwrap().padding_bytes, 0);
                    }
                }
            }
        }
    }
}
