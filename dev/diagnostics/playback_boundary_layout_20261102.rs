//! GPL-3.0-only. Normal-graph requested layouts only, no app/source/device open.
fn main() {
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "action":"normal-graph-requested-layouts",
            "boundary":kouphonic::application::Application::playback_boundary_requested_resource_accounting(),
            "application":kouphonic::application::Application::eq_requested_resource_accounting(),
            "optional_native_host":kouphonic::decoder_provider::optional_native_resource_accounting(),
            "application_created":false,
            "source_opened":false,
            "endpoint_opened":false,
            "scope":"Actual compiled normal Rust containing layouts and prior requested-envelope fields. No allocation high-water, native DLL initialization, whole native/process total or positive admission is inferred."
        }))
        .unwrap()
    );
}
