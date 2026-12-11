//! GPL-3.0-only. Exact opt-in ForceF64 public native witness; no GUI/setters.
#[path = "support/gate_a_headless_20261024.rs"]
mod witness;
fn main() {
    let result = (|| -> witness::Result<()> {
        let Some(fixtures) = witness::cli("--run-force-f64-public")? else {
            return Ok(());
        };
        unsafe { kouphonic::playback::runtime::initialize() };
        witness::module_handshake()?;
        witness::run_for(
            witness::WitnessCampaign::ForceF64,
            fixtures,
            false,
            kouphonic::application::Application::start_at,
            |_, _| {
                Ok(
                    serde_json::json!({"scope":"normal public snapshots only; no private timing or independent lossy PCM claim"}),
                )
            },
        )
    })();
    if let Err(e) = result {
        eprintln!("ForceF64 public witness HOLD: {e}");
        std::process::exit(1);
    }
}
