//! GPL-3.0-only. Normal-library public-API headless candidate; explicit mode only.
#[path = "support/gate_a_headless_20261024.rs"]
mod witness;
fn main() {
    let result = (|| -> witness::Result<()> {
        let Some(fixtures) = witness::cli("--run-gate-a-public")? else {
            return Ok(());
        };
        // Original main, after strict parsing, before COM or Application workers.
        unsafe { kouphonic::playback::runtime::initialize() };
        witness::run(
            fixtures,
            false,
            kouphonic::application::Application::start_at,
            |_, _| {
                Ok(
                    serde_json::json!({"scope":"normal library public snapshots only; no internal timing claims"}),
                )
            },
        )
    })();
    if let Err(e) = result {
        eprintln!("Gate A public witness HOLD: {e}");
        std::process::exit(1)
    }
}
