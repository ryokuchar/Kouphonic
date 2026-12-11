// SPDX-License-Identifier: GPL-3.0-only
//! Synthetic WAV admission and large-source controls; no filesystem or device.
use super::*;
use std::{
    io,
    sync::atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
struct Trace {
    reads: Mutex<Vec<(u64, usize)>>,
    drops: AtomicUsize,
}
struct Source {
    prefix: Vec<u8>,
    length: u64,
    audio: Option<(u64, u64)>,
    trace: Arc<Trace>,
    fault: Option<(usize, u8)>,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.trace.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"WAV-stack-header-synthetic".to_vec(),
            size: self.length,
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.length
    }
    fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
        let call = {
            let mut reads = self.trace.reads.lock().unwrap();
            reads.push((at, dst.len()));
            reads.len()
        };
        assert!(dst.len() <= MAX_READ_BYTES);
        if let Some((fail_at, mode)) = self.fault {
            if call == fail_at {
                if mode != 1 {
                    c.request();
                }
                return if mode == 2 {
                    c.check()
                } else {
                    Err(io::Error::from_raw_os_error(5))
                };
            }
        }
        c.check()?;
        let end = at.checked_add(dst.len() as u64).unwrap();
        assert!(end <= self.length);
        if let Some((start, length)) = self.audio {
            if at >= start && end <= start + length {
                // Independent nonzero, position-dependent signed16 PCM oracle.
                for (i, byte) in dst.iter_mut().enumerate() {
                    let relative = at - start + i as u64;
                    *byte = sample(relative / 2).to_le_bytes()[relative as usize % 2];
                }
                return Ok(());
            }
        }
        let start = usize::try_from(at).unwrap();
        dst.copy_from_slice(
            self.prefix
                .get(start..start + dst.len())
                .expect("control read only"),
        );
        Ok(())
    }
}
fn sample(frame: u64) -> i16 {
    ((frame % 60001) as i32 - 30000) as i16
}
fn input(prefix: Vec<u8>, trace: &Arc<Trace>) -> Box<dyn AdmittedSource> {
    Box::new(Source {
        length: prefix.len() as u64,
        prefix,
        audio: None,
        trace: trace.clone(),
        fault: None,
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
fn fmt() -> Vec<u8> {
    let mut f = 1u16.to_le_bytes().to_vec();
    f.extend(1u16.to_le_bytes());
    f.extend(48000u32.to_le_bytes());
    f.extend(96000u32.to_le_bytes());
    f.extend(2u16.to_le_bytes());
    f.extend(16u16.to_le_bytes());
    f
}
fn wave(junk: usize) -> Vec<u8> {
    let mut b = b"RIFF\0\0\0\0WAVE".to_vec();
    for _ in 0..junk {
        b.extend_from_slice(b"JUNK\0\0\0\0");
    }
    b.extend_from_slice(b"fmt \x10\0\0\0");
    b.extend(fmt());
    b.extend_from_slice(b"data\x02\0\0\0");
    b.extend(sample(0).to_le_bytes());
    let length = b.len() as u32 - 8;
    b[4..8].copy_from_slice(&length.to_le_bytes());
    b
}

#[test]
fn chunk_limit_keeps_exact_header_reads_and_nonempty_pcm() {
    for junk in [0, 4094, 4095] {
        let trace: Arc<Trace> = Arc::default();
        let result = Decoder::open(
            input(wave(junk), &trace),
            Cancellation::default(),
            segment(),
        );
        if junk == 4095 {
            assert!(matches!(result, Err(Error::Limit("WAV chunks"))));
            let reads = trace.reads.lock().unwrap();
            assert_eq!(reads.len(), 4099); // magic, root, 4095 JUNK, fmt header, fmt prefix
            assert_eq!(reads.last(), Some(&(12 + 4095 * 8 + 8, 16)));
        } else {
            let mut d = result.unwrap();
            let mut dst = [123.; 2];
            let read = d
                .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst))
                .unwrap();
            assert!(matches!(
                read,
                Read::Chunk(PresentationChunk { frames: 1, .. })
            ));
            assert_eq!(dst, [f64::from(sample(0)) / 32768., 123.]);
            assert!(matches!(
                d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst)),
                Ok(Read::End(_))
            ));
        }
        assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn partial_chunk_headers_missing_padding_and_partial_frames_are_refused() {
    for extra in 1..8 {
        let mut b = wave(0);
        b.extend(vec![0; extra]);
        let length = b.len() as u32 - 8;
        b[4..8].copy_from_slice(&length.to_le_bytes());
        assert!(matches!(
            probe(input(b, &Arc::default()), Cancellation::default()),
            Err(Error::Invalid("partial WAV chunk header"))
        ));
    }
    let mut odd = wave(0);
    odd[40..44].copy_from_slice(&1u32.to_le_bytes());
    assert!(matches!(
        probe(input(odd.clone(), &Arc::default()), Cancellation::default()),
        Err(Error::Invalid("WAV PCM frame/block/byte rate"))
    ));
    odd.pop();
    let length = odd.len() as u32 - 8;
    odd[4..8].copy_from_slice(&length.to_le_bytes());
    assert!(matches!(
        probe(input(odd, &Arc::default()), Cancellation::default()),
        Err(Error::Invalid("truncated WAV chunk"))
    ));
}

#[test]
fn fixed_header_reads_preserve_original_io_cancel_priority_and_owner() {
    let b = wave(1);
    // Every physical admission callback: magic, root, JUNK, fmt, prefix, data.
    for fail_at in 1..=6 {
        for mode in 1..=3 {
            let trace: Arc<Trace> = Arc::default();
            let source = Source {
                length: b.len() as u64,
                prefix: b.clone(),
                audio: None,
                trace: trace.clone(),
                fault: Some((fail_at, mode)),
            };
            let error = match Decoder::open(Box::new(source), Cancellation::default(), segment()) {
                Err(e) => e,
                Ok(_) => panic!("admission fault became success"),
            };
            if mode == 2 {
                assert!(matches!(error, Error::Canceled));
            } else {
                assert!(matches!(error, Error::Io(e) if e.raw_os_error() == Some(5)));
            }
            assert_eq!(trace.reads.lock().unwrap().len(), fail_at);
            assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
        }
    }
}

#[test]
fn large_rf64_late_seek_has_exact_nonempty_suffix_count_and_repeatable_eof() {
    // Logical source exceeds 4GiB; no large buffer or filesystem fixture exists.
    let frames = (1u64 << 32) + 37;
    let audio_len = frames * 2;
    let mut b = b"RF64\xff\xff\xff\xffWAVEds64\x1c\0\0\0".to_vec();
    b.extend((72 + audio_len).to_le_bytes());
    b.extend(audio_len.to_le_bytes());
    b.extend(frames.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend_from_slice(b"fmt \x10\0\0\0");
    b.extend(fmt());
    b.extend_from_slice(b"data\xff\xff\xff\xff");
    assert_eq!(b.len(), 80);
    let trace: Arc<Trace> = Arc::default();
    let source = Source {
        prefix: b,
        length: 80 + audio_len,
        audio: Some((80, audio_len)),
        trace: trace.clone(),
        fault: None,
    };
    let mut d = Decoder::open(Box::new(source), Cancellation::default(), segment()).unwrap();
    assert_eq!(d.spec().declared_frames, Some(frames));
    assert_eq!(
        trace
            .reads
            .lock()
            .unwrap()
            .iter()
            .map(|(_, n)| n)
            .sum::<usize>(),
        84
    );
    d.seek(d.segment(), frames - 37, 2).unwrap();
    let mut dst = [123.; 64];
    assert!(matches!(
        d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst)),
        Ok(Read::Chunk(PresentationChunk { frames: 37, .. }))
    ));
    for i in 0..37 {
        assert_eq!(dst[i], f64::from(sample(frames - 37 + i as u64)) / 32768.);
    }
    assert!(dst[37..].iter().all(|&v| v == 123.));
    for _ in 0..2 {
        let Read::End(end) = d
            .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst))
            .unwrap()
        else {
            panic!("missing EOF");
        };
        assert_eq!(end.observed_frames, frames);
    }
    assert_eq!(d.position(), frames);
    assert!(
        trace
            .reads
            .lock()
            .unwrap()
            .iter()
            .map(|(_, n)| n)
            .sum::<usize>()
            < 512
    );
    drop(d);
    assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
}

#[test]
fn largest_even_riff_root_decodes_and_seeks_across_four_gib_boundary() {
    // The largest admitted ordinary root is u32::MAX - 1. Including the root
    // header, this puts the last three signed16 frames beyond absolute 4GiB.
    let audio_len = u64::from(u32::MAX) - 37;
    let frames = audio_len / 2;
    let mut b = b"RIFF".to_vec();
    b.extend((u32::MAX - 1).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt \x10\0\0\0");
    b.extend(fmt());
    b.extend_from_slice(b"data");
    b.extend((audio_len as u32).to_le_bytes());
    assert_eq!(b.len(), 44);
    let trace: Arc<Trace> = Arc::default();
    let source = Source {
        prefix: b,
        length: 44 + audio_len,
        audio: Some((44, audio_len)),
        trace: trace.clone(),
        fault: None,
    };
    let mut d = Decoder::open(Box::new(source), Cancellation::default(), segment()).unwrap();
    assert_eq!(d.spec().declared_frames, Some(frames));
    let mut dst = [123.; 64];
    assert!(matches!(
        d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst)),
        Ok(Read::Chunk(_))
    ));
    assert_eq!(dst[0], f64::from(sample(0)) / 32768.);
    d.seek(d.segment(), frames - 37, 2).unwrap();
    dst.fill(123.);
    assert!(matches!(
        d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst)),
        Ok(Read::Chunk(PresentationChunk { frames: 37, .. }))
    ));
    for i in 0..37 {
        assert_eq!(dst[i], f64::from(sample(frames - 37 + i as u64)) / 32768.);
    }
    assert!(dst[37..].iter().all(|&v| v == 123.));
    for _ in 0..2 {
        let Read::End(end) = d
            .read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst))
            .unwrap()
        else {
            panic!("missing EOF");
        };
        assert_eq!(end.observed_frames, frames);
    }
    let reads = trace.reads.lock().unwrap();
    assert!(reads.iter().any(|&(at, n)| at + n as u64 > (1 << 32)));
    assert!(reads.iter().map(|(_, n)| n).sum::<usize>() < 128 * 1024);
    drop(reads);
    drop(d);
    assert_eq!(trace.drops.load(Ordering::SeqCst), 1);
}

#[test]
fn fixed_acquisition_budget_and_extent_fail_before_source_callback() {
    let trace: Arc<Trace> = Arc::default();
    let mut source = input(wave(0), &trace);
    let cancel = Cancellation::default();
    let mut h = Header {
        source: source.as_mut(),
        cancel: &cancel,
        read: MAX_HEADER_BYTES - 7,
    };
    assert!(matches!(h.fixed::<8>(0), Err(Error::Limit("header bytes"))));
    assert!(trace.reads.lock().unwrap().is_empty());
    h.read = 0;
    assert!(matches!(
        h.fixed::<8>(u64::MAX - 3),
        Err(Error::Invalid("truncated container header"))
    ));
    assert!(trace.reads.lock().unwrap().is_empty());
}
