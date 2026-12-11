//! Generated LIST classification, skipped-read and RIFF/RF64 boundary controls.
use super::*;
use crate::{metadata::tests::provider_pcm::Decoder, test_support::Sandbox};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
};

const PCM: [i16; 8] = [i16::MIN, -16384, -1234, 0, 1234, 16384, 30000, i16::MAX];

struct LocalFixture {
    _sandbox: Sandbox,
    path: PathBuf,
}
impl LocalFixture {
    fn new(bytes: &[u8]) -> Self {
        let sandbox = Sandbox::new("wav-list-admission");
        let path = sandbox.paths.root().join("generated-LIST-音楽.wav");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(bytes).unwrap();
        drop(file);
        Self {
            _sandbox: sandbox,
            path,
        }
    }
}

struct Wave {
    bytes: Vec<u8>,
    list_header: usize,
    data_header: usize,
}
fn chunk(bytes: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
    bytes.extend_from_slice(id);
    bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes.extend_from_slice(payload);
    if payload.len() & 1 != 0 {
        bytes.push(0);
    }
}
fn riff_size(bytes: &mut [u8]) {
    let size = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
}
fn wave(list: &[u8]) -> Wave {
    let mut bytes = b"RIFF\0\0\0\0WAVE".to_vec();
    let mut format = Vec::new();
    format.extend_from_slice(&1u16.to_le_bytes());
    format.extend_from_slice(&1u16.to_le_bytes());
    format.extend_from_slice(&8000u32.to_le_bytes());
    format.extend_from_slice(&16000u32.to_le_bytes());
    format.extend_from_slice(&2u16.to_le_bytes());
    format.extend_from_slice(&16u16.to_le_bytes());
    chunk(&mut bytes, b"fmt ", &format);
    let list_header = bytes.len();
    chunk(&mut bytes, b"LIST", list);
    let data_header = bytes.len();
    let mut payload = Vec::new();
    for sample in PCM {
        payload.extend_from_slice(&sample.to_le_bytes());
    }
    chunk(&mut bytes, b"data", &payload);
    riff_size(&mut bytes);
    Wave {
        bytes,
        list_header,
        data_header,
    }
}
fn ancillary(size: usize) -> Vec<u8> {
    assert!(size >= 4);
    let mut bytes = b"adtl".to_vec();
    if size >= 16 && size.is_multiple_of(2) {
        let mut label = 1u32.to_le_bytes().to_vec();
        label.resize(size - 12, b'x');
        *label.last_mut().unwrap() = 0;
        chunk(&mut bytes, b"labl", &label);
    } else {
        // Odd opaque ancillary bytes challenge only the outer padding policy.
        bytes.resize(size, 0xa5);
    }
    assert_eq!(bytes.len(), size);
    bytes
}
fn rf64(wave: Wave, listed_size: Option<u64>) -> Wave {
    let count = u32::from(listed_size.is_some());
    let mut bytes = b"RF64\xff\xff\xff\xffWAVEds64".to_vec();
    bytes.extend_from_slice(&(28 + count * 12).to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.extend_from_slice(&(PCM.len() as u64 * 2).to_le_bytes());
    bytes.extend_from_slice(&(PCM.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    if let Some(size) = listed_size {
        bytes.extend_from_slice(b"LIST");
        bytes.extend_from_slice(&size.to_le_bytes());
    }
    let shift = bytes.len() - 12;
    bytes.extend_from_slice(&wave.bytes[12..]);
    let list_header = wave.list_header + shift;
    let data_header = wave.data_header + shift;
    if listed_size.is_some() {
        bytes[list_header + 4..list_header + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    bytes[data_header + 4..data_header + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    let size = bytes.len() as u64 - 8;
    bytes[20..28].copy_from_slice(&size.to_le_bytes());
    Wave {
        bytes,
        list_header,
        data_header,
    }
}
fn admitted(fixture: &LocalFixture, playback: bool) -> (Projection, usize) {
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open(&fixture.path, &cancel).unwrap();
    let projection = if playback {
        admit_playback(&mut reader, &cancel)
    } else {
        admit(&mut reader, &cancel)
    }
    .unwrap();
    (projection, reader.bytes_read)
}
fn rejected(fixture: &LocalFixture, playback: bool) -> (MetadataError, usize) {
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open(&fixture.path, &cancel).unwrap();
    let result = if playback {
        admit_playback(&mut reader, &cancel)
    } else {
        admit(&mut reader, &cancel)
    };
    let error = match result {
        Err(error) => error,
        Ok(_) => panic!("malformed LIST was admitted"),
    };
    (error, reader.bytes_read)
}
fn ordered_pcm(fixture: &LocalFixture) {
    let mut decoder = Decoder::open(&fixture.path, Arc::new(AtomicBool::new(false))).unwrap();
    assert_eq!(decoder.format().total_frames, PCM.len() as u64);
    assert!(decoder.total_frames_known());
    decoder.seek_frame(0).unwrap();
    let mut position = 0;
    for _ in 0..=PCM.len() {
        let mut output = [f32::NAN; 3];
        let count = decoder.read(&mut output).unwrap();
        if count == 0 {
            assert_eq!(position, PCM.len());
            assert_eq!(decoder.position(), PCM.len() as u64);
            assert!(decoder.work().read_calls > 0);
            return;
        }
        assert!(position + count <= PCM.len());
        for (index, sample) in output[..count].iter().enumerate() {
            assert_eq!(*sample, f32::from(PCM[position + index]) / 32768.0);
        }
        position += count;
    }
    panic!("generated PCM did not reach actual EOF");
}

#[test]
fn ancillary_lists_skip_payload_reads_and_preserve_projection_and_pcm() {
    let mut reference = None;
    for size in [4, 5, MAX_METADATA_BYTES - 1, MAX_METADATA_BYTES + 4] {
        let source = wave(&ancillary(size));
        let fixture = LocalFixture::new(&source.bytes);
        for playback in [false, true] {
            let (projection, read) = admitted(&fixture, playback);
            // Signature 12 + fmt header/payload 24 + LIST header/type 12 + data header 8.
            assert_eq!(read, 56);
            assert_eq!(projection.bytes.len(), 44);
            assert_eq!(projection.bytes.capacity(), 44);
            assert_eq!(projection.audio_offset, source.data_header as u64 + 8);
            assert_eq!(projection.audio_len, PCM.len() as u64 * 2);
            assert_eq!(projection.duration_frames, PCM.len() as u64);
            if let Some(bytes) = &reference {
                assert_eq!(&projection.bytes, bytes);
            } else {
                reference = Some(projection.bytes);
            }
        }
        ordered_pcm(&fixture);
        assert_eq!(fs::read(&fixture.path).unwrap(), source.bytes);
    }
}

#[test]
fn non_info_classification_requests_no_heap_and_only_four_reader_bytes() {
    let payload = ancillary(MAX_METADATA_BYTES + 4);
    let source = wave(&payload);
    let fixture = LocalFixture::new(&source.bytes);
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open(&fixture.path, &cancel).unwrap();
    let mut tags = Vec::new();
    let mut count = 0;
    crate::playback::pcm::assert_no_heap(|| {
        wav_list(
            &mut reader,
            source.list_header as u64 + 8,
            payload.len() as u64,
            &mut tags,
            &mut count,
        )
        .unwrap();
    });
    assert_eq!(reader.bytes_read, 4);
    assert_eq!((tags.len(), tags.capacity(), count), (0, 0, 0));
    assert_eq!(fs::read(&fixture.path).unwrap(), source.bytes);
}

#[test]
fn info_cap_and_retained_tag_projection_are_preserved() {
    let mut near = b"INFO".to_vec();
    for _ in 0..31 {
        chunk(&mut near, b"XXXX", &[b'x'; 4096]);
    }
    chunk(&mut near, b"XXXX", &[b'x'; 3836]);
    assert_eq!(near.len(), MAX_METADATA_BYTES);
    let exact = wave(&near);
    let fixture = LocalFixture::new(&exact.bytes);
    let (projection, read) = admitted(&fixture, false);
    assert_eq!(projection.bytes.len(), 44);
    assert_eq!(read, 56 + MAX_METADATA_BYTES - 4);
    near.push(b'x');
    let oversized = wave(&near);
    let fixture = LocalFixture::new(&oversized.bytes);
    for playback in [false, true] {
        let (error, read) = rejected(&fixture, playback);
        assert!(matches!(error, MetadataError::Limit("WAV INFO")));
        assert_eq!(read, 48);
    }
    let mut info = b"INFO".to_vec();
    chunk(&mut info, b"INAM", b"Title\0");
    chunk(&mut info, b"IART", b"Artist\0");
    let source = wave(&info);
    let fixture = LocalFixture::new(&source.bytes);
    let metadata = crate::metadata::probe(&fixture.path, &AtomicBool::new(false)).unwrap();
    assert_eq!(metadata.title, "Title");
    assert_eq!(metadata.artist, "Artist");
    let (projection, read) = admitted(&fixture, true);
    assert_eq!(read, 56 + info.len() - 4);
    assert_eq!(projection.bytes.len(), source.data_header + 8);
    assert_eq!(
        &projection.bytes[36..],
        &source.bytes[36..source.data_header + 8]
    );
    assert_eq!(fs::read(&fixture.path).unwrap(), source.bytes);
}

#[test]
fn short_list_types_refuse_before_payload_read() {
    for size in 0..4 {
        let source = wave(&[b'x'; 3][..size]);
        let fixture = LocalFixture::new(&source.bytes);
        for playback in [false, true] {
            let (error, read) = rejected(&fixture, playback);
            assert!(matches!(
                error,
                MetadataError::Invalid("short WAV LIST type")
            ));
            assert_eq!(read, 44);
        }
        assert_eq!(fs::read(&fixture.path).unwrap(), source.bytes);
    }
}

#[test]
fn malformed_extent_and_missing_odd_padding_refuse_before_listtype_read() {
    for declared in [4096, u32::MAX] {
        let mut source = wave(b"adtl");
        source.bytes[source.list_header + 4..source.list_header + 8]
            .copy_from_slice(&declared.to_le_bytes());
        let fixture = LocalFixture::new(&source.bytes);
        let (error, read) = rejected(&fixture, true);
        assert!(matches!(error, MetadataError::Invalid("chunk extent")));
        assert_eq!(read, 44);
        assert_eq!(fs::read(&fixture.path).unwrap(), source.bytes);
    }
    let mut source = wave(b"adtlx");
    source.bytes.truncate(source.list_header + 8 + 5);
    riff_size(&mut source.bytes);
    let fixture = LocalFixture::new(&source.bytes);
    let (error, read) = rejected(&fixture, false);
    assert!(matches!(error, MetadataError::Invalid("chunk extent")));
    assert_eq!(read, 44);
    assert_eq!(fs::read(&fixture.path).unwrap(), source.bytes);
}

#[test]
fn rf64_list_size_table_and_odd_padding_preserve_checked_skip() {
    let payload = ancillary(MAX_METADATA_BYTES + 5);
    for listed_size in [None, Some(payload.len() as u64)] {
        let source = rf64(wave(&payload), listed_size);
        let fixture = LocalFixture::new(&source.bytes);
        for playback in [false, true] {
            let (projection, read) = admitted(&fixture, playback);
            assert_eq!(read, if listed_size.is_some() { 104 } else { 92 });
            assert_eq!(projection.bytes.len(), 80);
            assert_eq!(projection.bytes.capacity(), 80);
            assert_eq!(projection.audio_offset, source.data_header as u64 + 8);
            assert_eq!(projection.audio_len, PCM.len() as u64 * 2);
            assert_eq!(projection.duration_frames, PCM.len() as u64);
        }
        ordered_pcm(&fixture);
        assert_eq!(fs::read(&fixture.path).unwrap(), source.bytes);
    }
}

#[test]
fn rf64_list_overflow_and_table_extent_refuse_before_listtype_read() {
    for size in [u64::MAX, 4096] {
        let source = rf64(wave(b"adtl"), Some(size));
        let fixture = LocalFixture::new(&source.bytes);
        let (error, read) = rejected(&fixture, true);
        assert!(matches!(error, MetadataError::Invalid("chunk extent")));
        assert_eq!(read, 92);
        assert_eq!(fs::read(&fixture.path).unwrap(), source.bytes);
    }
}

#[test]
fn listtype_read_obeys_existing_cancellation_without_materialization() {
    let source = wave(b"adtl");
    let fixture = LocalFixture::new(&source.bytes);
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open(&fixture.path, &cancel).unwrap();
    cancel.store(true, Ordering::Release);
    let mut tags = Vec::new();
    let mut count = 0;
    assert!(matches!(
        wav_list(&mut reader, 44, 4, &mut tags, &mut count),
        Err(MetadataError::Canceled)
    ));
    assert_eq!(reader.bytes_read, 0);
    assert_eq!((tags.len(), tags.capacity(), count), (0, 0, 0));
    assert_eq!(fs::read(&fixture.path).unwrap(), source.bytes);
}

#[cfg(windows)]
#[test]
fn sparse_non_info_list_over_traversal_budget_refuses_before_subtype_access() {
    use std::{
        io::{Read, Seek, SeekFrom},
        os::windows::{fs::MetadataExt, io::AsRawHandle},
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    let mut source = wave(b"adtl");
    let list_size = MAX_HEADER_BYTES + 4;
    let data_header = source.list_header as u64 + 8 + list_size;
    let file_len = data_header + 8 + PCM.len() as u64 * 2;
    source.bytes[4..8].copy_from_slice(&u32::try_from(file_len - 8).unwrap().to_le_bytes());
    source.bytes[source.list_header + 4..source.list_header + 8]
        .copy_from_slice(&u32::try_from(list_size).unwrap().to_le_bytes());
    let prefix = &source.bytes[..source.list_header + 8 + 4];
    let tail = &source.bytes[source.data_header..];

    let sandbox = Sandbox::new("wav-list-traversal");
    let path = sandbox.paths.root().join("generated-sparse-LIST.wav");
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    let mut returned = 0;
    // FSCTL_SET_SPARSE affects only this fresh disposable generated file.
    // This reuses the existing Windows sparse-fixture API, with no fallback.
    assert_ne!(
        unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                0x0009_00c4,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        },
        0
    );
    file.set_len(file_len).unwrap();
    file.write_all(prefix).unwrap();
    file.seek(SeekFrom::Start(data_header)).unwrap();
    file.write_all(tail).unwrap();
    let metadata = file.metadata().unwrap();
    assert_eq!(metadata.len(), file_len);
    assert_ne!(metadata.file_attributes() & 0x0200, 0); // FILE_ATTRIBUTE_SPARSE_FILE.
    drop(file);

    let fixture = LocalFixture {
        _sandbox: sandbox,
        path,
    };
    for playback in [false, true] {
        let (error, read) = rejected(&fixture, playback);
        assert!(matches!(
            error,
            MetadataError::Limit("WAV header traversal")
        ));
        // Signature 12 + fmt header/payload 24 + LIST header 8. The valid
        // four-byte adtl subtype is present, but must not be requested.
        assert_eq!(read, 44);
    }

    // Inspect only the tiny authored regions, never materialize the sparse gap.
    let mut file = fs::File::open(&fixture.path).unwrap();
    let mut actual_prefix = vec![0; prefix.len()];
    file.read_exact(&mut actual_prefix).unwrap();
    assert_eq!(actual_prefix.as_slice(), prefix);
    file.seek(SeekFrom::Start(data_header)).unwrap();
    let mut actual_tail = vec![0; tail.len()];
    file.read_exact(&mut actual_tail).unwrap();
    assert_eq!(actual_tail.as_slice(), tail);
    assert_eq!(file.metadata().unwrap().len(), file_len);
}
