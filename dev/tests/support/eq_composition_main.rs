// Standalone diagnostic dispatch runs on the original main thread.
use crate::{application, playback};

pub(super) fn run() {
    if std::env::args().any(|a| {
        matches!(
            a.as_str(),
            "--run-f64-startup-semantic"
                | "--run-f64-controls-semantic"
                | "--run-f64-controls-remaining"
                | "--run-f64-startup-remaining"
                | "--run-f64-ingress-comparison"
                | "--run-f64-absence-controls"
                | "--run-f64-numerical-refusal"
        )
    }) {
        application::run_f64_startup();
        return;
    }
    if std::env::args()
        .any(|a| a == "--run-integer-startup-semantic" || a == "--run-integer-controls-semantic")
    {
        application::run_integer_startup();
        return;
    }
    if std::env::args().any(|a| a == "--run-common-f32-native" || a == "--check-common-f32-cli") {
        application::gate_a_native::main_common_f32();
        return;
    }
    if std::env::args().any(|a| a == "--run-f32-startup-semantic") {
        application::run_f32_startup();
        return;
    }
    if std::env::args().any(|a| a == "--run-gate-b-capture-control") {
        application::gate_a_native::main_capture_control();
        return;
    }
    if std::env::args()
        .any(|a| a == "--run-gate-b-diagnostic" || a == "--check-gate-b-diagnostic-cli")
    {
        application::gate_a_native::main_diagnostic();
        return;
    }
    if std::env::args().any(|a| a == "--run-gate-b-semantic") {
        application::run_gate_b();
        return;
    }
    if std::env::args().any(|a| a == "--run-gate-b-native" || a == "--check-gate-b-cli") {
        application::gate_a_native::main_gate_b();
        return;
    }
    if std::env::args().any(|a| a == "--run-gate-a-native" || a == "--check-cli" || a == "--help") {
        application::gate_a_native::main();
        return;
    }
    if std::env::args().any(|a| a == "--run-gate-a-semantic") {
        // Explicit original-main codec loading; this mode never opens audio/GUI
        // and supplies no positive admission object to the real Application.
        unsafe { playback::runtime::initialize() };
        application::run_gate_a();
        return;
    }
    if !std::env::args().any(|a| a == "--run-closed-eq-composition") {
        if std::env::args().len() != 1 {
            eprintln!("Unknown diagnostic mode; no codec, COM or audio startup.");
            std::process::exit(2);
        }
        println!("Closed EQ composition skipped: explicit diagnostic opt-in required.");
        return;
    }
    unsafe { playback::runtime::initialize() };
    application::closed_eq_composition::run();
}
