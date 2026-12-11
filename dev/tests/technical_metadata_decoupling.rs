use kouphonic_technical_metadata_harness::controls;
#[test]
fn technical_facts_roundtrip_and_stream_fingerprint() {
    controls::facts_roundtrip();
}
#[test]
fn source_content_additions_and_text_carrier_guards() {
    controls::content_additions();
}
#[test]
fn failed_probe_seen_union_and_last_good() {
    controls::failed_probe_preserves();
}
#[test]
fn atomic_failed_commit_and_canceled_publication() {
    controls::atomic_publication();
}
#[test]
fn current_only_old_database_and_companions_preserved() {
    controls::old_database_preserved();
}
#[test]
fn canceled_probe_keeps_busy_until_original_retirement() {
    controls::cancellation_retirement();
}
#[test]
fn partial_text_keeps_last_good_through_explicit_refresh() {
    controls::partial_text_and_explicit_refresh();
}
#[test]
fn canceled_scan_preserves_only_committed_prefix() {
    controls::canceled_scan_keeps_committed_prefix();
}
