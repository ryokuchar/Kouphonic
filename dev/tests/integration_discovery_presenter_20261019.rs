//! GPL-3.0-only. Actual request/ACK/progress projected by the cached presenter.
use super::*;

#[test]
fn integration_unchanged_date_refresh_acknowledges_each_request_in_cached_presenter() {
    let f = Fixture::new();
    let path = f.root.join("generated-date.wav");
    // Same conservative INFO fixture shape used by the application tests.
    fn chunk(out: &mut Vec<u8>, key: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(key);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if !data.len().is_multiple_of(2) { out.push(0); }
    }
    let mut wav = b"RIFF\0\0\0\0WAVE".to_vec();
    let mut format = Vec::new();
    format.extend_from_slice(&1u16.to_le_bytes());
    format.extend_from_slice(&2u16.to_le_bytes());
    format.extend_from_slice(&48000u32.to_le_bytes());
    format.extend_from_slice(&192000u32.to_le_bytes());
    format.extend_from_slice(&4u16.to_le_bytes());
    format.extend_from_slice(&16u16.to_le_bytes());
    chunk(&mut wav, b"fmt ", &format);
    let mut info = b"INFO".to_vec();
    chunk(&mut info, b"INAM", b"Date fixture\0");
    chunk(&mut info, b"ICRD", b"2026-10-19\0");
    chunk(&mut wav, b"LIST", &info);
    chunk(&mut wav, b"data", &[0u8; 256]);
    let length = (wav.len() - 8) as u32;
    wav[4..8].copy_from_slice(&length.to_le_bytes());
    std::fs::write(&path, &wav).unwrap();
    f.app.try_command(Command::Import(path.clone())).unwrap();
    wait(|| {
        let s = actual(&f.app);
        f.present(&s);
        s.import.request_id != 0 && s.import.retired && s.page.as_ref().is_some_and(|p| p.rows().len() == 1)
    });
    let s = actual(&f.app);
    let track = s.page.as_ref().unwrap().rows()[0].id();
    f.app.try_command(Command::Select { track, query_generation: s.query_generation }).unwrap();
    f.app.try_command(Command::MetadataVisible(true)).unwrap();
    wait(|| actual(&f.app).metadata.details.as_ref().is_some_and(|p| p.values.iter().any(|v| v.field == FieldId::Date && v.value.text == "2026-10-19")));
    let mut request = 0;
    let mut revision = actual(&f.app).database_generation;
    let mut metadata_revision = actual(&f.app).metadata.details.as_ref().unwrap().metadata_revision;
    for _ in 0..2 {
        let saved = actual(&f.app).metadata.saved.revision;
        f.app.try_command(Command::RefreshMetadata { saved_revision: saved }).unwrap();
        wait(|| {
            let s = actual(&f.app);
            f.present(&s);
            s.metadata.refresh.request_id > request && s.metadata.refresh.retired && s.metadata.details.as_ref().is_some_and(|p| p.metadata_revision > metadata_revision)
        });
        let s = actual(&f.app);
        f.present(&s);
        let p = s.metadata.refresh;
        assert_eq!((p.processed, p.target, p.committed, p.errors), (1, 1, 1, 0));
        assert_eq!(p.status, kouphonic::import::ImportStatus::Completed);
        assert!(s.database_generation > revision);
        let message = f.view.get_metadata_refresh_message();
        assert!(message.contains(&format!("Reread {}", p.request_id)), "{message}");
        assert!(message.contains("1 / 1 processed; 1 committed; 0 errors"), "{message}");
        assert!(!f.view.get_metadata_refresh_active());
        assert!(!f.view.get_metadata_cancelling());
        assert!(s.metadata.details.as_ref().unwrap().values.iter().any(|v| v.field == FieldId::Date && v.value.text == "2026-10-19"));
        for _ in 0..10 { f.present(&s); }
        assert_eq!(f.view.get_metadata_refresh_message(), message);
        println!("INTEGRATION Date same value: request={} mapping={} database_revision={} metadata_revision={} message={message:?}", p.request_id, p.mapping_revision, s.database_generation, s.metadata.details.as_ref().unwrap().metadata_revision);
        request = p.request_id;
        revision = s.database_generation;
        metadata_revision = s.metadata.details.as_ref().unwrap().metadata_revision;
    }
    assert_eq!(std::fs::read(path).unwrap(), wav);
    f.finish();
}
