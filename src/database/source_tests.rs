use super::*;
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
};

fn insert(db: &Database, path: &[u8], missing: i64) -> TrackId {
    db.c().execute("INSERT INTO tracks(path_key,original_path,title,artist,album,sort_key,search_key,file_bytes,modified_ns,sample_rate,channels,duration_frames,missing) VALUES(?1,?2,?3,'','','key','key',100,123,48000,2,64,?4)",params![b"identity".as_slice(),path,"private title".repeat(4000),missing]).unwrap();
    let id = TrackId::new(db.c().last_insert_rowid()).unwrap();
    use crate::metadata::technical::{
        Backend, Codec, Container, Facts, Native, Stream, TotalKind, Trim,
    };
    let facts = Facts::new(
        &crate::import_source::IdentifiedSource {
            path: PathBuf::new(),
            path_bytes: path.to_vec(),
            path_key: b"identity".to_vec(),
            size: 100,
            mtime_ns: 123,
        },
        Stream {
            backend: Backend::Symphonia,
            container: Container::Wave,
            codec: Codec::Pcm,
            profile: 0,
            stream_id: 0,
            stream_index: 0,
            stream_count: 1,
            default_audio_count: 0,
            sample_rate: 48000,
            channel_mask: 3,
            native: Native::Integer {
                signed: true,
                container_bits: 16,
                valid_bits: 16,
            },
            total_kind: TotalKind::Declared,
            total_frames: Some(64),
            trim: Trim::None,
            timebase_num: 1,
            timebase_den: 48000,
            capability_revision: 1,
            spec_revision: 1,
        },
    )
    .unwrap();
    db.c()
        .execute(
            "INSERT INTO track_technical VALUES(?1,?2,?3)",
            params![
                id.get(),
                facts.encode().unwrap(),
                facts.stream.fingerprint().unwrap()
            ],
        )
        .unwrap();
    id
}
#[test]
fn selected_source_is_checked_single_projection_and_reversible_utf16() {
    let sandbox = crate::test_support::Sandbox::new("database-source");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let mut wide: Vec<u16> = r"D:\generated\曲-".encode_utf16().collect();
    wide.push(0xd800);
    wide.extend(".wav".encode_utf16());
    let path = PathBuf::from(OsString::from_wide(&wide));
    let bytes: Vec<u8> = path
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    let id = insert(&db, &bytes, 0);
    let source = db.source(id).unwrap().unwrap();
    assert_eq!(
        source.path.as_os_str().encode_wide().collect::<Vec<_>>(),
        wide
    );
    assert_eq!(source.anchor.id(), id);
    assert_eq!(source.duration_frames, Some(64));
    assert_eq!(source.sample_rate, 48000);
    assert_eq!(source.path_key, b"identity");
    assert!(
        db.source(TrackId::new(id.get() + 1).unwrap())
            .unwrap()
            .is_none()
    );
    db.c()
        .execute("UPDATE tracks SET missing=1 WHERE id=?1", [id.get()])
        .unwrap();
    assert!(db.source(id).unwrap().is_none());
}
#[test]
fn invalid_stored_paths_and_incomplete_source_fields_fail_closed() {
    let sandbox = crate::test_support::Sandbox::new("database-source-invalid");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let id = insert(&db, &[1], 0);
    assert!(matches!(db.source(id), Err(LibraryError::InvalidSource)));
    let bytes: Vec<u8> = r"D:\generated.wav"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    db.c()
        .execute(
            "UPDATE tracks SET original_path=?1,sample_rate=NULL WHERE id=?2",
            params![bytes, id.get()],
        )
        .unwrap();
    assert!(matches!(db.source(id), Err(LibraryError::InvalidSource)));
}
