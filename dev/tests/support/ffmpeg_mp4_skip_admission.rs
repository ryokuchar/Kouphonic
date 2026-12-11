//! GPL-3.0-only. Structural MP4 padding controls on generated memory sources.
use super::*;
use std::ffi::c_void;

struct Memory {
    bytes: Vec<u8>,
    reads: Vec<(u64, u32)>,
    chunk: usize,
    failure: Option<(u64, u32, u64)>,
}
unsafe extern "C" fn read(
    context: *mut c_void,
    offset: u64,
    out: *mut u8,
    capacity: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let memory = unsafe { &mut *context.cast::<Memory>() };
    memory.reads.push((offset, capacity));
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if let Some((at, status, code)) = memory.failure
        && offset >= at
    {
        unsafe {
            *cause = code;
        }
        return status;
    }
    let size = (capacity as usize).min(memory.chunk);
    let Some(bytes) = memory.bytes.get(offset as usize..offset as usize + size) else {
        return IO;
    };
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, size);
        *actual = size as u32;
    }
    OK
}
impl Memory {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            reads: vec![],
            chunk: usize::MAX,
            failure: None,
        }
    }
    fn source(&mut self) -> Source {
        Source {
            size: size_of::<Source>() as u32,
            flags: 0,
            context: (self as *mut Self).cast(),
            read_at: Some(read),
            length: self.bytes.len() as u64,
        }
    }
    fn inspect(&mut self, cancel: &AtomicBool) -> Result<(u32, Mp4)> {
        inspect(self.source(), cancel).map(|(kind, mp4, _)| (kind, mp4))
    }
    fn status(&mut self) -> u32 {
        match self.inspect(&AtomicBool::new(false)) {
            Ok((kind, _)) => kind + 100,
            Err(error) => error.status,
        }
    }
}
fn atom(tag: &[u8; 4], size: usize, extended: bool) -> Vec<u8> {
    let mut bytes = vec![0; size];
    bytes[..4].copy_from_slice(&(if extended { 1 } else { size as u32 }).to_be_bytes());
    bytes[4..8].copy_from_slice(tag);
    if extended {
        bytes[8..16].copy_from_slice(&(size as u64).to_be_bytes());
    }
    bytes
}
fn anchored(prefix: Vec<u8>) -> Vec<u8> {
    [prefix, atom(b"ftyp", 16, false), atom(b"moov", 8, false)].concat()
}

#[test]
fn leading_skip_standard_extended_and_short_callbacks_reach_structural_mp4() {
    for (size, extended) in [(8, false), (24, false), (16, true), (32, true)] {
        for chunk in [usize::MAX, 1, 7] {
            let mut source = Memory::new(anchored(atom(b"skip", size, extended)));
            source.chunk = chunk;
            assert_eq!(source.status(), MP4 + 100);
            assert!(source.reads.iter().all(|(_, size)| *size <= 32));
        }
    }
}

#[test]
fn leading_skip_invalid_and_truncated_extents_keep_structural_failure() {
    for declared in [2u64, 7, 15, u64::MAX] {
        let mut bytes = anchored(atom(b"skip", 16, true));
        bytes[8..16].copy_from_slice(&declared.to_be_bytes());
        assert_eq!(Memory::new(bytes).status(), INVALID);
    }
    for declared in [2u32, 7, 1000, u32::MAX] {
        let mut bytes = anchored(atom(b"skip", 8, false));
        bytes[..4].copy_from_slice(&declared.to_be_bytes());
        assert_eq!(Memory::new(bytes).status(), INVALID);
    }
    for length in [8, 9, 12, 15] {
        let mut bytes = atom(b"skip", 16, true);
        bytes.truncate(length);
        assert_eq!(Memory::new(bytes).status(), INVALID);
    }
    let mut bytes = atom(b"skip", 8, false);
    bytes.extend([0; 4]);
    assert_eq!(Memory::new(bytes).status(), INVALID);
}

#[test]
fn leading_skip_body_is_opaque_and_not_searched_for_nested_atoms() {
    let mut padding = atom(b"skip", 1024 * 1024, false);
    padding[64..72].copy_from_slice(&atom(b"moof", 8, false));
    let mut source = Memory::new(anchored(padding));
    assert_eq!(source.status(), MP4 + 100);
    assert_eq!(
        source.reads,
        [
            (0, 7),
            (7, 25),
            (0, 8),
            (1024 * 1024, 8),
            (1024 * 1024 + 16, 8)
        ]
    );
}

#[test]
fn leading_skip_retains_atom_count_and_nesting_limits() {
    let mut exact = Memory::new(
        [
            atom(b"skip", 8, false).repeat(4095),
            atom(b"moov", 8, false),
        ]
        .concat(),
    );
    assert_eq!(exact.status(), MP4 + 100);
    assert_eq!(exact.reads.len(), 4098);
    let mut excess = Memory::new(
        [
            atom(b"skip", 8, false).repeat(4096),
            atom(b"moov", 8, false),
        ]
        .concat(),
    );
    assert_eq!(excess.status(), LIMIT);
    assert_eq!(excess.reads.len(), 4098);
    let mut nested = atom(b"moov", 8, false);
    for _ in 0..6 {
        let mut outer = atom(b"moov", nested.len() + 8, false);
        outer[8..].copy_from_slice(&nested);
        nested = outer;
    }
    assert_eq!(
        Memory::new([atom(b"skip", 8, false), nested].concat()).status(),
        LIMIT
    );
}

#[test]
fn leading_skip_preserves_unsupported_container_and_track_validation() {
    for tag in [b"moof", b"mvex", b"cmov"] {
        assert_eq!(
            Memory::new([atom(b"skip", 8, false), atom(tag, 8, false)].concat()).status(),
            UNSUPPORTED
        );
    }
    assert_eq!(
        Memory::new([atom(b"skip", 8, false), atom(b"trak", 8, false)].concat()).status(),
        INVALID
    );
    // A valid padding extent alone establishes no audio stream or codec.
    // Full decoder open still owns those checks; this function is structural.
    let mut zero = atom(b"skip", 24, false);
    zero[..4].fill(0);
    zero[16..24].copy_from_slice(&atom(b"moof", 8, false));
    assert_eq!(Memory::new(zero).status(), MP4 + 100);
}

#[test]
fn leading_skip_preserves_cancellation_and_original_callback_error() {
    let mut canceled = Memory::new(anchored(atom(b"skip", 8, false)));
    assert_eq!(
        canceled
            .inspect(&AtomicBool::new(true))
            .err()
            .unwrap()
            .status,
        CANCELED
    );
    assert!(canceled.reads.is_empty());
    for status in [IO, CANCELED] {
        let mut source = Memory::new(anchored(atom(b"skip", 40, false)));
        source.failure = Some((40, status, 1234));
        let error = source.inspect(&AtomicBool::new(false)).err().unwrap();
        assert_eq!((error.status, error.cause), (status, 1234));
        assert_eq!(source.reads.last(), Some(&(40, 8)));
    }
}

#[test]
fn leading_skip_generated_alac_reaches_same_native_codec_and_exact_pcm_eof() {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetModuleHandleW(name: *const u16) -> *mut c_void;
            fn GetModuleFileNameW(module: *mut c_void, path: *mut u16, size: u32) -> u32;
        }
        let sdk = std::path::PathBuf::from(std::env::var_os("FFMPEG_DIR").unwrap());
        for name in ["avcodec-62.dll", "avformat-62.dll", "avutil-60.dll"] {
            let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
            assert!(!module.is_null());
            let mut path = [0u16; 32768];
            let length =
                unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            assert!(length > 0 && (length as usize) < path.len());
            let actual =
                std::path::PathBuf::from(std::ffi::OsString::from_wide(&path[..length as usize]));
            assert_eq!(
                std::fs::canonicalize(&actual).unwrap(),
                std::fs::canonicalize(
                    std::env::var_os("KOUPHONIC_UNIT_RUNTIME_ROOT")
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|| sdk.join("bin"))
                        .join(name)
                )
                .unwrap()
            );
            println!("EXACT_SDK_ORIGIN {name} {}", actual.display());
        }
    }
    // Retained CC0 generated carrier: move its existing eight-byte free box
    // before ftyp and rename it skip. Total prefix length and every media/chunk
    // offset stay unchanged; no fixture/owner file is modified or written.
    let original = include_bytes!(
        "../../artifacts/decoder-ffmpeg-backend-20261018-r1/wide-fixtures/alac16.mp4"
    );
    assert_eq!(&original[..8], b"\0\0\0\x1cftyp");
    assert_eq!(&original[28..36], b"\0\0\0\x08free");
    let derived = [
        b"\0\0\0\x08skip".as_slice(),
        &original[..28],
        &original[36..],
    ]
    .concat();
    assert_eq!(derived.len(), original.len());
    assert_eq!(&derived[36..], &original[36..]);
    let mut source = Memory::new(derived);
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let mut decoder = crate::decode::Decoder::new(source.source(), cancel, AUTO).unwrap();
    assert_eq!(
        (decoder.info.container, decoder.info.codec),
        (MP4, CODEC_ALAC)
    );
    assert_eq!(
        (
            decoder.spec.sample_rate,
            decoder.spec.channels,
            decoder.spec.valid_bits
        ),
        (48000, 2, 16)
    );
    let mut samples = [0i32; 1024];
    let mut frames = 0u64;
    for _ in 0..100 {
        let mut pcm = Pcm {
            size: size_of::<Pcm>() as u32,
            reserved: I32,
            data: samples.as_mut_ptr().cast(),
            capacity_bytes: size_of_val(&samples) as u64,
            frames: 512,
            representation: 0,
            start_frame: 0,
        };
        let mut spec = Spec::default();
        let status = unsafe { decoder.read(&mut pcm, &mut spec) }.unwrap();
        assert_eq!(pcm.start_frame, frames);
        if status == EOF {
            assert_eq!((frames, pcm.frames), (32768, 0));
            return;
        }
        assert_eq!(status, OK);
        assert!((1..=512).contains(&pcm.frames));
        for n in 0..pcm.frames as usize {
            for channel in 0..2 {
                let value = ((frames as u32 + n as u32).wrapping_mul(1664525))
                    .wrapping_add((channel as u32).wrapping_mul(1013904223))
                    .wrapping_add(0x9386a5d7) as i32
                    & !0xffff;
                assert_eq!(samples[n * 2 + channel], value);
            }
        }
        frames += u64::from(pcm.frames);
    }
    panic!("Generated ALAC did not reach actual EOF within its finite read budget");
}
