use kouphonic_technical_metadata_review::controls::independent as controls;
#[test]
fn schema_corruption_is_refused_and_preserved() {
    controls::review_schema_corruption_preservation();
}
#[test]
fn cancel_after_sql_work_rolls_back_all_publication() {
    controls::review_mid_transaction_cancellation();
}
#[test]
fn stale_refresh_cannot_replace_technical_facts() {
    controls::review_stale_refresh_fences();
}
#[test]
fn success_after_cancel_is_discarded_and_source_stays_pinned() {
    controls::review_cancellation_success_and_source_pin();
}
#[test]
fn supported_complete_empty_replaces_last_good() {
    controls::review_complete_empty_replaces_last_good();
}
#[test]
fn mismatched_probe_observation_creates_no_track() {
    controls::review_bad_probe_observation_is_not_published();
}
#[test]
fn failed_refresh_preserves_last_good_facts_and_text() {
    controls::review_failed_refresh_retains_facts_and_selected_values();
}
