//! GPL-3.0-only. Pure error composition; no cleanup/retirement receipt.
use super::*;
#[test]
fn opening_cleanup_preserves_original_fault_and_code(){
    for (fault,cause) in [(transport::SourceFault::ResourceLimit,Cause::Limit),
                         (transport::SourceFault::Unsupported,Cause::Unsupported)] {
        let mut primary=failure(fault,cause,"Original open refusal");
        primary.diagnostic.os_code=Some(123);
        let cleanup=failure(transport::SourceFault::Internal,Cause::Backend,"Original cleanup failure");
        let merged=opening_cleanup_error(primary,cleanup);
        assert_eq!(merged.fault,fault);assert_eq!(merged.diagnostic.cause,cause);
        assert_eq!(merged.diagnostic.os_code,Some(123));
        assert!(merged.diagnostic.detail.starts_with("Original open refusal; cleanup"));
        assert!(merged.diagnostic.detail.contains("Original cleanup failure"));
    }
    let primary=failure(transport::SourceFault::ResourceLimit,Cause::Limit,"曲".repeat(2000));
    let cleanup=failure(transport::SourceFault::Internal,Cause::Backend,"x".repeat(2000));
    let merged=opening_cleanup_error(primary,cleanup);
    assert!(merged.diagnostic.detail.len()<=diagnostic_text::BYTES);
    assert_eq!(merged.fault,transport::SourceFault::ResourceLimit);
}
