//! GPL-3.0-only. Synthetic controls for the production owner; no endpoint opens.

use super::*;

#[test]
fn device_admission_rejects_invalid_pinned_ids_before_lookup() {
    for id in [
        String::new(),
        "a\0b".into(),
        "曲".repeat(4097),
        "😀".repeat(2049),
    ] {
        assert!(
            select_endpoint(
                Some(&id),
                |_| panic!("Invalid ID reached native lookup"),
                |_, _| Ok(())
            )
            .is_err()
        );
    }
}

#[test]
fn device_admission_preserves_opaque_unicode_at_limit_and_native_failure() {
    let id = "😀".repeat(2048);
    assert_eq!(
        select_endpoint(
            Some(&id),
            |actual| Ok(actual == id),
            |_, _| panic!("Pinned fallback")
        ),
        Ok(true)
    );
    assert_eq!(
        select_endpoint::<()>(
            Some("missing 曲"),
            |_| Err(Fault::Com(-77)),
            |_, _| panic!("Pinned fallback")
        ),
        Err(Fault::Com(-77))
    );
}

#[test]
fn native_id_decode_refuses_invalid_utf16_and_preserves_boundary() {
    for units in [
        vec![],
        vec![0],
        vec![65, 0, 66],
        vec![0xd800],
        vec![65; 4097],
    ] {
        assert!(decode_endpoint_id(&units).is_err());
    }
    let id = "😀".repeat(2048);
    assert_eq!(
        decode_endpoint_id(&id.encode_utf16().collect::<Vec<_>>()),
        Ok(id)
    );
}

#[test]
fn enumeration_bounds_count_aggregate_and_never_returns_partial_success() {
    assert_eq!(
        collect_endpoints(257, |_| panic!("Oversized collection accessed")),
        Err(Fault::Resource(CAPACITY))
    );
    assert!(
        collect_endpoints(0, |_| panic!("Empty collection accessed"))
            .unwrap()
            .is_empty()
    );
    let mut calls = 0;
    assert_eq!(
        collect_endpoints(17, |_| {
            calls += 1;
            Ok("曲".repeat(4096))
        }),
        Err(Fault::Resource(CAPACITY))
    );
    assert_eq!(calls, 17);
    assert_eq!(
        collect_endpoints(16, |_| Ok("曲".repeat(4096)))
            .unwrap()
            .len(),
        16
    );
    assert_eq!(
        collect_endpoints(256, |i| Ok(format!("endpoint {i} 曲")))
            .unwrap()
            .len(),
        256
    );
    let mut calls = 0;
    assert_eq!(
        collect_endpoints(3, |i| {
            calls += 1;
            if i == 1 {
                Err(Fault::Com(-77))
            } else {
                Ok("first".into())
            }
        }),
        Err(Fault::Com(-77))
    );
    assert_eq!(calls, 2);
}
