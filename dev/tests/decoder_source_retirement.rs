//! Source retirement storage controls with fixed ABI close outcomes only.
//! No runtime admission, codec, file, output owner or device is fabricated.
use super::*;
use worker::Source;
#[path = "support/audio_quality.rs"]
mod fixture;
use std::cell::Cell;

thread_local! {
    static CLOSE_STATUS: Cell<u32> = const { Cell::new(abi::OK) };
    static CLOSES: Cell<usize> = const { Cell::new(0) };
}
unsafe extern "C" fn close(_: u64) -> u32 {
    CLOSES.with(|v| v.set(v.get() + 1));
    CLOSE_STATUS.with(Cell::get)
}
unsafe extern "C" fn last_error(_: u64, info: *mut abi::ErrorInfo, _: *mut u8, _: u32) -> u32 {
    unsafe {
        (*info).native_code = -73;
        (*info).source_cause = 123;
    }
    abi::OK
}
struct Authority;
impl super::super::Authority for Authority {
    fn validate(&mut self, _: &worker::Segment) -> Result<()> {
        panic!("Retired source must reject before authority or native entry")
    }
}
fn source(
    storage: Storage,
    with_session: bool,
) -> (FfmpegSource<Authority>, Arc<Mutex<Option<Diagnostic>>>) {
    CLOSE_STATUS.with(|v| v.set(abi::OK));
    CLOSES.with(|v| v.set(0));
    let segment = fixture::segment();
    let (_, _, control) = fixture::transport(&segment);
    let runtime = OptionalRuntime::unavailable("Storage control only");
    let facts = OptionalFacts {
        seek_supported: true,
        container: abi::MP4,
        codec: abi::CODEC_AAC_LC,
        profile: 0,
        stream_index: 0,
        stream_count: 1,
        default_audio_count: 1,
        native: segment.spec.native,
        rate: segment.spec.rate,
        mask: 3,
        exact_total: segment.spec.exact_presentation_total,
        trim_known: true,
        timebase: segment.spec.timebase,
    };
    let session = with_session.then(|| Session {
        runtime: runtime.clone(),
        api: abi::Api {
            close: Some(close),
            last_error: Some(last_error),
            ..Default::default()
        },
        id: 73,
        callback: None,
        facts,
        revision: 7,
        integrity: 0,
        observed: None,
        trim_known: true,
        header_gain: None,
        close_status: abi::OK,
        close_error: None,
    });
    let diagnostic = Arc::new(Mutex::new(None));
    let source = FfmpegSource {
        runtime,
        session,
        pending: None,
        guard: SourceGuard::new(
            segment,
            control.cancellation(1),
            Rc::new(RefCell::new(Authority)),
            diagnostic.clone(),
        ),
        facts,
        storage,
        completion: Arc::new(Mutex::new(None)),
        optional_completion: Arc::new(Mutex::new(None)),
        header_gain: Arc::new(Mutex::new(None)),
        expected_header_gain: None,
        expected_origin: None,
        expected_adts: None,
        expected_pce: None,
        format: OptionalFormat::Mp4Audio,
        cursor: 1234,
        sought: true,
        _permit: Permit(Arc::new(AtomicBool::new(true))),
    };
    (source, diagnostic)
}
fn storages() -> [Storage; 3] {
    let n = MAX_CHUNK_FRAMES * pcm::MAX_CHANNELS;
    [
        Storage::I32(vec![73; n].into_boxed_slice()),
        Storage::F32(vec![0.25; n].into_boxed_slice()),
        Storage::F64(vec![-0.5; n].into_boxed_slice()),
    ]
}
struct NoConsumer;
impl ChunkConsumer for NoConsumer {
    fn push(&mut self, _: processing::Input<'_>) -> transport::Result<()> {
        panic!("Retired source must not deliver PCM")
    }
}
fn assert_terminal(source: &mut FfmpegSource<Authority>) {
    let fence = SourceFence {
        identity: source.guard.segment().identity,
        decode_generation: source.decode_generation(),
    };
    assert_eq!(source.seek(fence, 0), Err(transport::SourceFault::Internal));
    assert!(matches!(
        source.consume(fence, &mut NoConsumer),
        Err(ReadFailure::Source(transport::SourceFault::Internal))
    ));
    let mut stale = fence;
    stale.decode_generation += 1;
    assert_eq!(
        source.seek(stale, 0),
        Err(transport::SourceFault::SourceChanged)
    );
}

#[test]
fn retired_native_source_releases_each_pcm_representation_without_allocating() {
    for storage in storages() {
        let (mut source, _) = source(storage, true);
        let (_, before, request, representation) = source.storage.descriptor();
        assert_eq!(
            before,
            MAX_CHUNK_FRAMES * pcm::MAX_CHANNELS * if representation == abi::F64 { 8 } else { 4 }
        );
        let (result, allocations, _) = crate::performance_support::allocations(|| source.retire());
        result.unwrap();
        assert_eq!(allocations, 0);
        assert_eq!(source.storage.descriptor().1, 0, "retained PCM after close");
        assert_eq!(source.storage.descriptor().2, request);
        assert_eq!(source.storage.descriptor().3, representation);
        assert!(source.session.is_none());
        assert_eq!(source.cursor, 1234);
        assert!(source.sought);
        assert!(source.guard.local_cancel().is_requested());
        source.retire().unwrap();
        assert_eq!(CLOSES.with(Cell::get), 1);
        assert_terminal(&mut source);
        println!("retired representation={representation} released_requested_bytes={before}");
    }
}

#[test]
fn unopened_native_source_releases_pcm_on_retirement_without_native_close() {
    for storage in storages() {
        let (mut source, _) = source(storage, false);
        source.retire().unwrap();
        assert_eq!(
            source.storage.descriptor().1,
            0,
            "unopened source retained PCM"
        );
        assert_eq!(CLOSES.with(Cell::get), 0);
        assert_terminal(&mut source);
    }
}

#[test]
fn failed_native_close_retains_pcm_session_and_original_error() {
    for storage in storages() {
        let (mut source, diagnostic) = source(storage, true);
        let original = failure(
            transport::SourceFault::Malformed,
            Cause::Malformed,
            "Original decoder fault survives cleanup failure",
        );
        source.fail(original.clone());
        let before = source.storage.descriptor();
        CLOSE_STATUS.with(|v| v.set(abi::IO));
        assert_eq!(source.retire(), Err(transport::SourceFault::ReadIo(123)));
        assert_eq!(source.storage.descriptor(), before);
        assert_eq!(source.session.as_ref().unwrap().id, 73);
        assert!(source.runtime.poisoned.load(Ordering::Acquire));
        assert_eq!(*diagnostic.lock().unwrap(), Some(original.diagnostic));
        assert_eq!(source.retire(), Err(transport::SourceFault::ReadIo(123)));
        assert_eq!(source.storage.descriptor(), before);
        assert_eq!(CLOSES.with(Cell::get), 1);
        assert_terminal(&mut source);
    }
}
