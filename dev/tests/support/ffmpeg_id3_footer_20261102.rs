// SPDX-License-Identifier: GPL-3.0-only
// Actual adapter/three-node SDK component; host admission remains separate.
use super::*;
struct FooterMemory {
    bytes: Vec<u8>,
    footer_at: usize,
    audio_at: usize,
    reads: Vec<(u64, usize)>,
    failure: Option<(u64, bool)>,
    handle: u64,
}
fn syncsafe(n: u32) -> [u8; 4] {
    [
        (n >> 21) as u8 & 127,
        (n >> 14) as u8 & 127,
        (n >> 7) as u8 & 127,
        n as u8 & 127,
    ]
}
impl FooterMemory {
    fn new(audio: &[u8], revision: u8, body: usize) -> Self {
        assert!(body >= 12);
        let mut bytes = vec![0; body + 20];
        bytes[..10].copy_from_slice(&[b'I', b'D', b'3', 4, revision, 0x10, 0, 0, 0, 0]);
        bytes[6..10].copy_from_slice(&syncsafe(body as u32));
        bytes[10..14].copy_from_slice(b"TIT2");
        bytes[14..18].copy_from_slice(&syncsafe(body as u32 - 10));
        bytes[20] = 3; // UTF-8 text payload, complete frame, no padding before footer
        bytes[21..10 + body].fill(b'A');
        let mut footer: [u8; 10] = bytes[..10].try_into().unwrap();
        footer[..3].copy_from_slice(b"3DI");
        bytes[body + 10..body + 20].copy_from_slice(&footer);
        bytes.extend_from_slice(audio);
        Self {
            bytes,
            footer_at: body + 10,
            audio_at: body + 20,
            reads: vec![],
            failure: None,
            handle: 0,
        }
    }
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(footer_read),
            length: self.bytes.len() as u64,
        }
    }
    fn no_body(&self) {
        for &(at, n) in &self.reads {
            assert!(n <= 32768);
            assert!(
                at + n as u64 <= 10
                    || (at >= self.footer_at as u64 && at + n as u64 <= self.audio_at as u64)
                    || at >= self.audio_at as u64,
                "opaque read {at}+{n}"
            );
        }
    }
}
unsafe extern "C" fn footer_read(
    context: *mut c_void,
    at: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let m = unsafe { &mut *context.cast::<FooterMemory>() };
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if let Some((from, cancel)) = m.failure
        && at >= from
    {
        m.reads.push((at, cap as usize));
        if cancel {
            assert_eq!(unsafe { crate::cancel(m.handle) }, OK);
        }
        unsafe {
            *cause = 1117;
        }
        return IO;
    }
    if at == m.bytes.len() as u64 {
        return EOF;
    }
    let Some(remaining) = m.bytes.len().checked_sub(at as usize) else {
        return IO;
    };
    let n = remaining.min(cap as usize);
    if n == 0 {
        return IO;
    }
    m.reads.push((at, n));
    unsafe {
        ptr::copy_nonoverlapping(m.bytes.as_ptr().add(at as usize), out, n);
        *actual = n as u32;
    }
    OK
}

#[test]
fn d39_native_real_frame_footer_revisions_pcm_f64_seek_and_eof() {
    native_origins();
    let mut cases = 0;
    let mut legs = 0;
    for channels in [1, 2] {
        let name = format!("adts-c{channels}-r48000");
        let audio = std::fs::read(root().join(format!("{name}.aac"))).unwrap();
        let oracle = std::fs::read(root().join(format!("{name}.reference.f32")))
            .unwrap()
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect::<Vec<_>>();
        let total = (oracle.len() / channels) as u64;
        for revision in [0, 1, 254] {
            for body in [15, 65550] {
                let mut m = Box::new(FooterMemory::new(&audio, revision, body));
                let mut d =
                    Decoder::new(m.source(), Arc::new(AtomicBool::new(false)), AUTO).unwrap();
                assert_eq!(
                    &m.reads[..4],
                    &[
                        (0, 7),
                        (7, 3),
                        (m.footer_at as u64, 10),
                        (m.audio_at as u64, 7)
                    ]
                );
                for double in [false, true] {
                    if double {
                        d.seek(0).unwrap();
                    }
                    suffix(&mut d, &oracle, 0, double);
                    legs += 1;
                    for target in [0, 1, 1023, 1024, total - 1, total] {
                        d.seek(target).unwrap();
                        suffix(&mut d, &oracle, target, double);
                        legs += 1;
                    }
                }
                m.no_body();
                drop(d);
                cases += 1;
            }
        }
    }
    assert_eq!((cases, legs), (12, 168));
    println!(
        "D39_NATIVE positive_carriers={cases} original_independent_F32_F64_suffix_EOF_legs={legs} header10_separate_footer10_ADTS7_no_opaque_read=true decoder_bytes={} Io_bytes={} bootstrap_bytes={}",
        size_of::<Decoder>(),
        size_of::<Io>(),
        size_of::<crate::admission::AdtsBootstrap>()
    );
}

#[test]
fn d39_native_footer_actual_io_malformed_and_reconstruction_conflicts_stay_atomic_sticky() {
    let audio = std::fs::read(root().join("adts-c2-r48000.aac")).unwrap();
    let mut cases = 0;
    for mode in 0..14 {
        let mut m = Box::new(FooterMemory::new(&audio, 1, 65550));
        if mode < 10 {
            m.bytes[m.footer_at + mode] ^= 1;
        }
        let source = m.source();
        let mut id = 0;
        assert_eq!(unsafe { crate::open(&source, AUTO, &mut id) }, OK);
        m.handle = id;
        if mode == 10 || mode == 11 {
            m.failure = Some((m.footer_at as u64, mode == 11));
        }
        let mut info = StreamInfo {
            size: size_of::<StreamInfo>() as u32,
            ..Default::default()
        };
        let mut spec = Spec {
            size: size_of::<Spec>() as u32,
            ..Default::default()
        };
        let expected = if mode == 10 || mode == 11 {
            IO
        } else {
            INVALID
        };
        if mode >= 12 {
            assert_eq!(unsafe { crate::stream_info(id, &mut info, &mut spec) }, OK);
            let mut data = [0u8; 8192];
            let mut pcm = Pcm {
                size: size_of::<Pcm>() as u32,
                reserved: 0,
                data: data.as_mut_ptr(),
                capacity_bytes: 8192,
                frames: 0,
                representation: 0,
                start_frame: 0,
            };
            assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, OK);
            assert!(pcm.frames > 0);
            if mode == 12 {
                // Both mirrored bytes change compatibly: valid grammar and same codec/view facts, new original bytes.
                m.bytes[4] = 2;
                m.bytes[m.footer_at + 4] = 2;
            } else {
                m.bytes[m.footer_at + 9] ^= 1;
            }
            assert_eq!(unsafe { crate::seek(id, 73) }, INVALID);
        } else {
            assert_eq!(
                unsafe { crate::stream_info(id, &mut info, &mut spec) },
                expected,
                "mode{mode}"
            );
        }
        let calls = m.reads.len();
        let mut data = [0xa5u8; 8192];
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: F64,
            data: data.as_mut_ptr(),
            capacity_bytes: 8192,
            frames: 77,
            representation: 99,
            start_frame: 88,
        };
        assert_eq!(unsafe { crate::read(id, &mut pcm, &mut spec) }, expected);
        assert!(data.iter().all(|b| *b == 0xa5));
        assert_eq!(
            (pcm.frames, pcm.representation, pcm.start_frame),
            (77, 99, 88)
        );
        assert_eq!(unsafe { crate::seek(id, 0) }, expected);
        assert_eq!(m.reads.len(), calls);
        assert_eq!(unsafe { crate::close(id) }, OK);
        m.no_body();
        cases += 1;
    }
    println!(
        "D39_NATIVE_FAILURE cases={cases} all10_footer_mutations_actual_IO_and_IOpluscancel_new_valid_same_view_headerfooter_conflict=true no_after_failure_callbacks_unchanged_destination_metadata_original_close=true"
    );
}
