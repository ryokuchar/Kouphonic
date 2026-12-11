//! Real decoder integer-borrow allocation, PCM, seek and terminal controls.
use crate::*;
use std::io;

struct Source(Vec<u8>);
impl AdmittedSource for Source {
    fn identity(&self) -> SourceIdentity {
        SourceIdentity {
            object_key: b"scratch-control".to_vec(),
            size: self.byte_len(),
            modification_ns: 1,
        }
    }
    fn byte_len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], cancel: &Cancellation) -> io::Result<()> {
        cancel.check()?;
        out.copy_from_slice(
            self.0
                .get(at as usize..at as usize + out.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}
fn decoder(channels: usize) -> Decoder {
    let frames = 1537;
    let mut bytes = Vec::new();
    bytes.extend(b"RIFF");
    bytes.extend((36 + frames * channels as u32 * 2).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend((channels as u16).to_le_bytes());
    bytes.extend(48000u32.to_le_bytes());
    bytes.extend((48000 * channels as u32 * 2).to_le_bytes());
    bytes.extend((channels as u16 * 2).to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend((frames * channels as u32 * 2).to_le_bytes());
    for sample in 0..frames * channels as u32 {
        bytes.extend((sample as i16 - 1700).to_le_bytes());
    }
    Decoder::open(
        Box::new(Source(bytes)),
        Cancellation::default(),
        Segment {
            source_generation: 1,
            decode_generation: 1,
            track_segment: 1,
            handoff_ticket: None,
        },
    )
    .unwrap()
}
fn read(d: &mut Decoder, cap: usize, at: u64) -> usize {
    let channels = d.spec().channels;
    match d
        .with_native(d.segment(), cap, |input| {
            assert_eq!(input.chunk.start_frame, at);
            let NativePcm::I32(samples) = input.samples else {
                panic!("integer native precision changed")
            };
            assert_eq!(samples.len(), input.chunk.frames * channels);
            for (i, &value) in samples.iter().enumerate() {
                assert_eq!(
                    value,
                    (((at as usize * channels + i) as i16 - 1700) as i32) << 16
                );
            }
            input.chunk.frames
        })
        .unwrap()
    {
        NativeRead::Chunk { value, .. } => value,
        NativeRead::End(_) => panic!("unexpected EOF"),
    }
}

#[test]
fn integer_scratch_tracks_real_spans_and_reuses_backing_through_seek() {
    for channels in [1, 2] {
        let mut d = decoder(channels);
        let n = read(&mut d, 512, 0);
        assert_eq!(n, 512);
        let bytes = d.native_scratch.capacity() * std::mem::size_of::<i32>();
        println!("SCRATCH channels={channels} frames={n} backing_bytes={bytes}");
        assert_eq!(bytes, 512 * channels * 4);
        let pointer = d.native_scratch.as_ptr();
        let mut at = n as u64;
        while at < 1537 {
            at += read(&mut d, 512, at) as u64;
        }
        assert_eq!(d.native_scratch.as_ptr(), pointer);
        assert_eq!(d.native_scratch.capacity() * 4, bytes);
        for _ in 0..2 {
            assert!(matches!(
                d.with_native(d.segment(), 512, |_| panic!("EOF callback"))
                    .unwrap(),
                NativeRead::End(End {
                    observed_frames: 1537,
                    ..
                })
            ));
        }
        d.seek(d.segment(), 511, 2).unwrap();
        assert!(read(&mut d, 127, 511) > 0);
        assert_eq!(d.native_scratch.as_ptr(), pointer);
    }
}

#[test]
fn integer_scratch_grows_for_larger_spans_and_bad_requests_do_not_grow_it() {
    let mut d = decoder(2);
    assert_eq!(read(&mut d, 1, 0), 1);
    assert_eq!(d.native_scratch.capacity(), 2);
    for cap in [0, MAX_OUTPUT_FRAMES + 1] {
        assert!(matches!(
            d.with_native(d.segment(), cap, |_| panic!("bad request callback")),
            Err(Error::WrongOutput)
        ));
        assert_eq!(d.position(), 1);
        assert_eq!(d.native_scratch.capacity(), 2);
    }
    let frames = read(&mut d, 512, 1);
    assert_eq!(frames, 512);
    assert_eq!(d.native_scratch.capacity(), 1024);
    let frames = read(&mut d, MAX_OUTPUT_FRAMES, 513);
    assert!(frames > 512);
    assert_eq!(d.native_scratch.capacity(), frames * 2);
    assert!(d.native_scratch.capacity() <= MAX_NATIVE_SAMPLES);
}
