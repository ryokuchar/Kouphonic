//! Native mapping/cleanup and UI projection controls; no worker or audio device.
#![cfg(windows)]
slint::slint! { export component MainWindow inherits Window {
 in property <bool> closing; in property <bool> can-play;
 in property <bool> transport-blocked; in-out property <bool> transport-stoppable;
}}
#[allow(dead_code)]
#[path = "../../src/ui/media_controls.rs"]
mod media_ui;
#[allow(dead_code)]
#[path = "../../src/platform/media_controls.rs"]
mod native_controls;
#[allow(dead_code)]
#[path = "../../src/ui/transport_state.rs"]
mod transport_ui;
