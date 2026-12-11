//! Fresh validation seed only. No storage, native initializer, source or endpoint.
fn main() {
    let mut settings = kouphonic::settings::Settings::default();
    assert!(!settings.eq.processing_bypassed);
    settings.volume_percent = 2;
    let bytes = kouphonic::settings::serialized_settings(&settings).unwrap();
    use std::io::Write;
    std::io::stdout().lock().write_all(&bytes).unwrap();
}
