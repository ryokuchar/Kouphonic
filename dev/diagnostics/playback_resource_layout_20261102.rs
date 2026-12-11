//! Actual normal-graph layouts only; no runtime initializer/source/endpoint.
fn main() {
    println!(
        "{}",
        serde_json::json!({
            "layout_graph":"normal",
            "application":kouphonic::application::Application::eq_requested_resource_accounting(),
            "optional_native_owner":kouphonic::decoder_provider::optional_native_resource_accounting(),
            "persistent_source_provider":kouphonic::playback::app_engine::source_provider_persistent_resource_accounting(),
            "scope":"Actual normal graph Rust layouts/category reservation only. No native initializer, source open, endpoint, or whole-process RAM acceptance."
        })
    );
}
