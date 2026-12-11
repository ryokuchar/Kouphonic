//! The current native lifecycle grants metadata inspection and playback separately.
use super::*;

fn denies_playback(
    key: &str,
    bytes: usize,
    sha256: &str,
    format: OptionalFormat,
    representation: u32,
) {
    unsafe { crate::playback::runtime::initialize() };
    let runtime = crate::playback::runtime::get();
    assert!(runtime.available(), "{}", runtime.unavailable_reason());
    assert_eq!(runtime.set_id(), kouphonic_ffmpeg_host::lifecycle::set_id());
    let root = std::env::var_os("KOUPHONIC_NATIVE_CALLBACK_FIXTURES")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    let fixture = std::fs::read(root.join(key)).unwrap();
    assert_eq!(fixture.len(), bytes);
    assert!(kouphonic_ffmpeg_host::hash(&fixture)
        .unwrap()
        .eq_ignore_ascii_case(sha256));

    let sandbox = crate::test_support::Sandbox::new("native-inspection-authority");
    let path = sandbox.paths.root().join("inspection-source");
    std::fs::write(&path, &fixture).unwrap();
    let observation = import_source::identify(&path).unwrap();
    let file = Arc::new(import_source::open_verified_overlapped(&observation).unwrap());
    let source = io::FileSource::new(file, observation, None).unwrap();
    let mut session =
        Session::open(runtime, source, decode::Cancellation::default(), format, None).unwrap();
    let revision = session.revision;
    let before_reads = D09_ORIGINAL_READS.with(std::cell::Cell::get);
    let sentinel = 0x5a5a5a5a5a5a5a5au64;
    let mut caller = [sentinel; 1024];
    let failure = match unsafe {
        session.read(caller.as_mut_ptr().cast(), size_of_val(&caller), representation)
    } {
        Err(error) => error,
        Ok(_) => panic!("Inspection authority returned playback PCM"),
    };
    assert_eq!(failure.fault, transport::SourceFault::Internal);
    assert!(failure.diagnostic.detail.contains("FFmpeg status=10"), "{failure:?}");
    let seek_error = session.seek(0).unwrap_err();
    assert_eq!(seek_error.fault, transport::SourceFault::Internal);
    assert!(seek_error.diagnostic.detail.contains("FFmpeg status=10"), "{seek_error:?}");
    assert_eq!(caller, [sentinel; 1024]);
    assert_eq!(session.revision, revision);
    assert_eq!(D09_ORIGINAL_READS.with(std::cell::Cell::get), before_reads);

    session.close().unwrap();
    session.close().unwrap();
    drop(session);
    assert!(super::resource_accounting()["active"].is_null());
    assert_eq!(std::fs::read(&path).unwrap(), fixture);
    drop(std::fs::OpenOptions::new().write(true).open(&path).unwrap());
}

#[test]
#[ignore = "Requires the current approved native runtime and the hash-bound synthetic Opus fixture"]
fn opus_inspection_authority_refuses_read_and_seek_before_callback() {
    denies_playback(
        "dev/target/playback-generalization-20261102-r1/decoder-d09-qualification-fixtures-r1/reference-r4/family0-c2-v15.opus",
        77937,
        "58AAAF71360D14F5ED82D9975B34FEA3807700D88BCB6DFFCFCADEF9612481CB",
        OptionalFormat::OggOpus,
        abi::F32,
    );
}

#[test]
#[ignore = "Requires the current approved native runtime and the hash-bound synthetic ALAC fixture"]
fn alac_inspection_authority_refuses_read_and_seek_before_callback() {
    denies_playback(
        "dev/target/playback-generalization-20261102-r1/alac-tail-fixtures-r31-r2/alac-c1-b20-r48000-n4099-end1025-v0-scale1.m4a",
        11002,
        "b2f555da6b460fc615ae5a27b983b2468c4719bb6a265c52ebdcb8422d9b2163",
        OptionalFormat::Mp4Audio,
        abi::F64,
    );
}
