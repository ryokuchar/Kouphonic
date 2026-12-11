//! GPL-3.0-only. Display compiler ownership observation, not graph/audio admission.
use super::*;
use kouphonic_processing::eq::*;

#[test]
fn coefficient_only_response_has_no_heap_or_certificate_owner() {
    let bands: [BandSpec; 32] = std::array::from_fn(|i| BandSpec {
        id: i as u64 + 1,
        frequency_hz: 20.0 + i as f64 * 500.0,
        gain_db: 3.0,
        q: 1.0,
    });
    for precision in [pcm::Precision::F32, pcm::Precision::F64] {
        let profile = ProfileDspSpec {
            enabled: true,
            bands: &bands,
            suppress_boosts: true,
        };
        let mut calls = 0;
        let allocation_watch = AllocationWatch::begin();
        let compiled = compile_response(profile, 48000, precision, || false);
        let identity = compiled
            .as_ref()
            .map(CompiledResponse::response_identity)
            .map_err(|e| *e);
        let copied = compiled.clone();
        let canceled = compile_response(profile, 48000, precision, || {
            calls += 1;
            calls == 4
        });
        let events = allocation_watch.finish();
        let compiled = compiled.unwrap();
        let identity = identity.unwrap();
        let copied = copied.unwrap();
        assert_eq!(compiled.coefficient_view().len(), 32);
        assert_eq!(identity, copied.response_identity());
        assert_eq!(identity.precision, precision);
        assert!(identity.rounded_sections.iter().all(Option::is_some));
        assert_eq!(canceled.unwrap_err(), DspError::Canceled);
        assert_eq!(calls, 4);
        assert_eq!(events, 0);
        println!(
            "DISPLAY_OWNERSHIP|precision={precision:?}|response_bytes={}|heap_events={events}|bands=32|cancel_polls={calls}",
            CompiledResponse::BYTES
        );
    }
}
