//! GPL-3.0-only. Finite provisional SRC public witness; opt-in only, no GUI/setters.
#[path = "support/gate_a_headless_20261024.rs"]
mod witness;
fn main() {
    let result = (|| -> witness::Result<()> {
        let Some(fixtures) = witness::cli("--run-gate-b-public")? else {
            return Ok(());
        };
        unsafe { kouphonic::playback::runtime::initialize() };
        witness::module_handshake()?;
        witness::run_gate_b(
            fixtures,
            false,
            kouphonic::application::Application::start_at,
            |_, _| {
                Ok(
                    serde_json::json!({"scope":"normal library public snapshots; SRC source units retained, no internal service timing claim"}),
                )
            },
        )
    })();
    if let Err(e) = result {
        eprintln!("Gate B public witness HOLD: {e}");
        std::process::exit(1)
    }
}
