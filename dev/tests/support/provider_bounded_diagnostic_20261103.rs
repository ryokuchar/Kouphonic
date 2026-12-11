//! Original provider error-text resource controls; no file/native/device work.
use super::*;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Message<'a>(&'a str);
impl fmt::Display for Message<'_> {
    fn fmt(&self, writer: &mut fmt::Formatter<'_>) -> fmt::Result {
        writer.write_str(self.0)
    }
}

#[test]
fn provider_resource_diagnostic_large_input_never_materializes_before_scalar_limit() {
    let input = "x".repeat(1024 * 1024);
    let (error, calls, bytes) = crate::performance_support::allocations(|| {
        failure(
            transport::SourceFault::Malformed,
            Cause::Malformed,
            Message(&input),
        )
    });
    assert_eq!(error.fault, transport::SourceFault::Malformed);
    assert_eq!(error.diagnostic.cause, Cause::Malformed);
    assert_eq!(error.diagnostic.os_code, None);
    assert_eq!(error.diagnostic.detail, "x".repeat(512));
    assert!(
        calls <= 1 && bytes <= 2048,
        "own formatter requests: calls={calls} bytes={bytes}"
    );
}

#[test]
fn provider_resource_diagnostic_unicode_prefix_and_short_error_semantics_are_preserved() {
    for input in [
        String::new(),
        "Native source failed (1117).".into(),
        "Aé界🙂\0".repeat(300),
    ] {
        let expected: String = input.chars().take(512).collect();
        let error = failure(
            transport::SourceFault::ReadIo(1117),
            Cause::Io,
            Message(&input),
        );
        assert_eq!(error.fault, transport::SourceFault::ReadIo(1117));
        assert_eq!(error.diagnostic.cause, Cause::Io);
        assert_eq!(error.diagnostic.detail, expected);
        assert!(
            error
                .diagnostic
                .detail
                .is_char_boundary(error.diagnostic.detail.len())
        );
    }
}

struct Chunks<'a>(&'a AtomicUsize);
impl fmt::Display for Chunks<'_> {
    fn fmt(&self, writer: &mut fmt::Formatter<'_>) -> fmt::Result {
        for _ in 0..4096 {
            self.0.fetch_add(1, Ordering::Relaxed);
            writer.write_str("é🙂")?;
        }
        Ok(())
    }
}
#[test]
fn provider_resource_diagnostic_stops_original_chunked_formatter_at_limit() {
    let calls = AtomicUsize::new(0);
    let error = failure(
        transport::SourceFault::Internal,
        Cause::Backend,
        Chunks(&calls),
    );
    assert_eq!(error.diagnostic.detail.chars().count(), 512);
    assert_eq!(error.diagnostic.detail, "é🙂".repeat(256));
    assert!(
        calls.load(Ordering::Relaxed) <= 257,
        "formatter was evaluated beyond its original scalar limit"
    );
}
