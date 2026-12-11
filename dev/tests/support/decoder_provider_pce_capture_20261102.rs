// GPL-3.0-only. Actual original FileSource callbacks; no native/profile grant.
use super::*;
use std::io::Write;

struct Fixture(std::path::PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}
fn original() -> Vec<u8> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let table = std::fs::read_to_string(root.join("dev/artifacts/playback-generalization-20261102-r1/decoder-refusal-d-r1/implementation-r73-adts-profiles/MAX_PCE_CASES.tsv")).unwrap();
    std::fs::read(root.join(table.lines().next().unwrap().split('\t').nth(1).unwrap())).unwrap()
}
fn fixture(bytes: &[u8]) -> Fixture {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!(
            "pce-provider-{}-{}.aac",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    output.write_all(bytes).unwrap();
    output.sync_all().unwrap();
    drop(output);
    Fixture(path)
}
fn callback(
    fixture: &Fixture,
    origin: adts_envelope::Observation,
    expected: adts_pce_capture::Expected,
) -> Box<Callback> {
    let observation = import_source::identify(&fixture.0).unwrap();
    let file = Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
    Box::new(Callback {
        source: io::FileSource::new(file, observation, None).unwrap(),
        cancel: decode::Cancellation::default(),
        origin: Default::default(),
        adts_capture: Some(adts_envelope::Capture::new(origin)),
        pce_capture: Some(adts_pce_capture::Capture::new(expected)),
        fault: None,
        resources: None, // No native handle or admission is constructed here.
    })
}
fn call(callback: &mut Callback, at: u64, storage: &mut [u8]) -> (u32, u32) {
    let mut actual = 77;
    let mut cause = 99;
    let status = unsafe {
        read_at(
            (callback as *mut Callback).cast(),
            at,
            storage.as_mut_ptr(),
            storage.len() as u32,
            &mut actual,
            &mut cause,
        )
    };
    assert_eq!(cause, 0);
    (status, actual)
}
fn inspect_file(bytes: &[u8]) -> (Fixture, Inspection) {
    let file = fixture(bytes);
    let observation = import_source::identify(&file.0).unwrap();
    let inspected = super::super::inspect(observation, decode::Cancellation::default()).unwrap();
    (file, inspected)
}

#[test]
fn pce_provider_recognition_uses_exact_original_prefix_and_footer_offsets() {
    let audio = original();
    for body in [None, Some(513usize)] {
        let mut bytes = Vec::new();
        let prefix = if let Some(body) = body {
            let mut header = *b"ID3\x04\0\x10\0\0\0\0";
            // v2.4 size excludes the header and separate footer.
            let size = body;
            for i in 0..4 {
                header[9 - i] = ((size >> (7 * i)) & 127) as u8;
            }
            bytes.extend(header);
            bytes.resize(10 + body, 0x55);
            let mut footer = header;
            footer[..3].copy_from_slice(b"3DI");
            bytes.extend(footer);
            bytes.len()
        } else {
            0
        };
        bytes.extend(&audio);
        D12_RECOGNITION_READS.with(|reads| reads.borrow_mut().clear());
        let (_file, inspected) = inspect_file(&bytes);
        let expected = inspected.adts_pce.unwrap();
        assert_eq!(expected.physical_start(), (prefix + 7) as u64);
        assert_eq!(expected.original_length(), bytes.len() as u64);
        assert_eq!(
            expected.pce().encoded(),
            &audio[7..7 + expected.pce().encoded().len()]
        );
        let reads = D12_RECOGNITION_READS.with(|r| r.borrow().clone());
        assert!(reads.iter().all(|&(at, n)| n <= adts_framing::MAX_PCE_BYTES
            && (at < 12 || at >= prefix.saturating_sub(10) as u64)));
        if body.is_some() {
            assert!(reads.contains(&((prefix - 10) as u64, 10)));
            assert!(reads.iter().all(|&(at, n)| at >= prefix as u64
                || at + n as u64 <= 10
                || at == (prefix - 10) as u64));
        }
    }
}

#[test]
fn pce_provider_new_equal_facts_comment_conflict_is_sticky_before_callback_success() {
    let bytes = original();
    let (_original, inspected) = inspect_file(&bytes);
    let origin = inspected.adts_origin.unwrap();
    let expected = inspected.adts_pce.unwrap();
    let target = 7 + expected.pce().encoded().len() - 1;
    let mut alternative = bytes;
    alternative[target] ^= 1;
    let (_alternative, other) = inspect_file(&alternative);
    assert_eq!(
        expected.pce().facts(),
        other.adts_pce.unwrap().pce().facts()
    );
    let file = fixture(&alternative);
    let mut callback = callback(&file, origin, expected);
    let mut storage = vec![0xa5; target + 1];
    let before = D09_ORIGINAL_READS.with(std::cell::Cell::get);
    assert_eq!(call(&mut callback, 0, &mut storage), (abi::INVALID, 0));
    let error = callback.check().unwrap_err();
    assert_eq!(
        (error.fault, error.diagnostic.cause),
        (
            transport::SourceFault::SourceChanged,
            Cause::ConfigurationChanged
        )
    );
    assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before + 1);
    callback.cancel.request();
    storage.fill(0xa5);
    assert_eq!(call(&mut callback, 0, &mut storage), (abi::INVALID, 0));
    assert!(storage.iter().all(|&b| b == 0xa5));
    assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before + 1);
    assert_eq!(
        callback.check().unwrap_err().diagnostic.cause,
        Cause::ConfigurationChanged
    );
    // Explicitly destroy original callback/FileSource before removing fixture.
    drop(callback);
}

#[test]
fn pce_provider_callback_requires_complete_fresh_original_reconstruction_coverage() {
    let bytes = original();
    let (file, inspected) = inspect_file(&bytes);
    let origin = inspected.adts_origin.unwrap();
    let expected = inspected.adts_pce.unwrap();
    let mut callback = callback(&file, origin, expected);
    let mut storage = vec![0xa5; 7 + expected.pce().encoded().len()];
    assert_eq!(
        call(&mut callback, 0, &mut storage),
        (abi::OK, storage.len() as u32)
    );
    assert_eq!(
        callback.pce_capture.as_mut().unwrap().finish(),
        Ok(expected)
    );
    callback
        .pce_capture
        .as_mut()
        .unwrap()
        .begin_reconstruction()
        .unwrap();
    assert!(!callback.pce_capture.as_ref().unwrap().complete());
    assert_eq!(
        call(&mut callback, 0, &mut storage),
        (abi::OK, storage.len() as u32)
    );
    assert_eq!(
        callback.pce_capture.as_mut().unwrap().finish(),
        Ok(expected)
    );
    callback
        .pce_capture
        .as_mut()
        .unwrap()
        .begin_reconstruction()
        .unwrap();
    assert_eq!(call(&mut callback, 0, &mut storage[..7]), (abi::OK, 7));
    let error = callback.pce_capture.as_mut().unwrap().finish().unwrap_err();
    assert_eq!(error.class(), adts_pce_capture::Class::SourceChanged);
    assert_eq!(
        callback.check().unwrap_err().fault,
        transport::SourceFault::SourceChanged
    );
    let before = D09_ORIGINAL_READS.with(std::cell::Cell::get);
    storage.fill(0xa5);
    assert_eq!(call(&mut callback, 0, &mut storage), (abi::INVALID, 0));
    assert!(storage.iter().all(|&b| b == 0xa5));
    assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before);
    drop(callback);
}
