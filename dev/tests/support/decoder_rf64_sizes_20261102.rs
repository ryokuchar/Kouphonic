// SPDX-License-Identifier: GPL-3.0-only
//! Pure RF64 resolver controls; no decoder/provider or physical-source claim.
#[path = "../../../crates/decoder-core/src/rf64_sizes.rs"]
mod rf64_sizes;
use rf64_sizes::{Class, Error, Resolver, TableLayout, checked_padded_end};

fn table(entries: &[([u8; 4], u64)]) -> Vec<u8> {
    entries
        .iter()
        .flat_map(|(id, n)| id.iter().copied().chain(n.to_le_bytes()))
        .collect()
}

#[test]
fn layout_matches_independent_u128_math_and_host_conversion() {
    for n in [0, 1, 7, 8, 9, 4096, u32::MAX] {
        let oracle = 28u128 + 12u128 * u128::from(n);
        let layout = TableLayout::new(u64::try_from(oracle).unwrap(), n).unwrap();
        assert_eq!(u128::from(layout.table_bytes()), oracle - 28);
        assert_eq!(
            u128::from(layout.scratch_bytes()),
            u128::from(n).div_ceil(8)
        );
        assert_eq!(layout.trailing_bytes(), 0);
        let expected_host = usize::try_from(oracle - 28).and_then(|table| {
            usize::try_from(u128::from(n).div_ceil(8)).map(|scratch| (table, scratch))
        });
        match expected_host {
            Ok(lengths) => assert_eq!(layout.host_lengths(), Ok(lengths)),
            Err(_) => assert_eq!(layout.host_lengths(), Err(Error::HostSizeOverflow)),
        }
        assert_eq!(
            TableLayout::new(u64::try_from(oracle - 1).unwrap(), n),
            Err(Error::TableExtent)
        );
    }
    // Maximum u32 ds64 body can carry this many complete records.
    let largest = (u32::MAX - 28) / 12;
    let layout = TableLayout::new(u64::from(u32::MAX), largest).unwrap();
    assert_eq!(
        layout.trailing_bytes(),
        u64::from(u32::MAX) - 28 - 12 * u64::from(largest)
    );
    assert_eq!(
        TableLayout::new(u64::from(u32::MAX), largest + 1),
        Err(Error::TableExtent)
    );
}

#[test]
fn opaque_reserved_tail_is_not_a_record() {
    let layout = TableLayout::new(u64::MAX, 1).unwrap();
    assert_eq!(layout.table_bytes(), 12);
    assert_eq!(layout.trailing_bytes(), u64::MAX - 40);
    let bytes = table(&[(*b"JUNK", 3)]);
    let mut used = [0xff];
    let mut r = Resolver::new(8, 1, &bytes, &mut used, 1).unwrap();
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(3));
    assert_eq!(r.finish(), 0);
}

#[test]
fn empty_table_and_ordinary_sizes_have_no_lookup_work() {
    let mut r = Resolver::new(0, 0, &[], &mut [], 0).unwrap();
    assert_eq!(r.resolve(*b"fmt ", 16), Ok(16));
    assert_eq!(r.resolve(*b"JUNK", 0), Ok(0));
    assert_eq!(r.resolve(*b"data", u32::MAX), Ok(0));
    assert_eq!(r.lookup_steps(), 0);
    assert_eq!(r.finish(), 0);
}

#[test]
fn repeated_ids_use_ordered_occurrences_without_cross_id_ordering() {
    let bytes = table(&[(*b"JUNK", 3), (*b"LIST", 2), (*b"JUNK", 5), (*b"JUNK", 5)]);
    let mut used = [0xff];
    let mut r = Resolver::new(8, 4, &bytes, &mut used, 16).unwrap();
    assert_eq!(r.resolve(*b"LIST", u32::MAX), Ok(2));
    for expected in [3, 5, 5] {
        assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(expected));
    }
    assert_eq!(r.resolve(*b"data", u32::MAX), Ok(8));
    assert_eq!(r.lookup_steps(), 2 + 1 + 3 + 4);
    assert_eq!(r.finish(), 0);
}

#[test]
fn ordinary_same_id_does_not_consume_a_sentinel_occurrence() {
    let bytes = table(&[(*b"JUNK", 9)]);
    let mut used = [0];
    let mut r = Resolver::new(8, 1, &bytes, &mut used, 1).unwrap();
    assert_eq!(r.resolve(*b"JUNK", 4), Ok(4));
    assert_eq!(r.finish(), 1);
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(9));
    assert_eq!(r.finish(), 0);
}

#[test]
fn missing_id_and_exhausted_occurrences_are_malformed_and_never_reused() {
    let bytes = table(&[(*b"JUNK", 3)]);
    let mut used = [0];
    let mut r = Resolver::new(8, 1, &bytes, &mut used, 4).unwrap();
    assert_eq!(
        r.resolve(*b"LIST", u32::MAX),
        Err(Error::MissingOccurrence { id: *b"LIST" })
    );
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(3));
    assert_eq!(
        r.resolve(*b"JUNK", u32::MAX),
        Err(Error::MissingOccurrence { id: *b"JUNK" })
    );
    assert_eq!(r.finish(), 0);
    assert_eq!(r.lookup_steps(), 3);
}

#[test]
fn later_data_uses_auxiliary_authority_and_never_reuses_it() {
    let bytes = table(&[(*b"data", 99)]);
    let mut used = [0];
    let mut r = Resolver::new(8, 1, &bytes, &mut used, 1).unwrap();
    assert_eq!(r.resolve(*b"data", u32::MAX), Ok(8));
    assert_eq!(r.resolve(*b"data", u32::MAX), Ok(99));
    assert_eq!(r.lookup_steps(), 1);
    assert_eq!(r.finish(), 0);
    assert_eq!(r.resolve(*b"data", u32::MAX), Err(Error::LookupBudget));
}

#[test]
fn unused_duplicate_record_is_reported_without_collapsing_occurrences() {
    let bytes = table(&[(*b"JUNK", 3), (*b"JUNK", 3)]);
    let mut used = [0];
    let mut r = Resolver::new(8, 2, &bytes, &mut used, 2).unwrap();
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(3));
    assert_eq!(r.finish(), 1);
}

#[test]
fn malformed_table_slices_are_rejected_before_touching_scratch() {
    for length in [0, 1, 11, 13, 23, 24] {
        let bytes = vec![0; length];
        let mut used = [0xa5];
        assert!(matches!(
            Resolver::new(0, 1, &bytes, &mut used, 99),
            Err(Error::TableBytes)
        ));
        assert_eq!(used, [0xa5]);
    }
}

#[test]
fn malformed_scratch_lengths_are_rejected_without_mutation() {
    let bytes = table(&[(*b"JUNK", 3)]);
    for length in [0, 2, 12] {
        let mut used = vec![0xa5; length];
        assert!(matches!(
            Resolver::new(0, 1, &bytes, &mut used, 99),
            Err(Error::ScratchBytes)
        ));
        assert!(used.iter().all(|b| *b == 0xa5));
    }
}

#[test]
fn bitset_crosses_byte_boundaries_and_initializes_once() {
    let entries: Vec<_> = (0..19).map(|n| (*b"JUNK", n)).collect();
    let bytes = table(&entries);
    let mut used = [0xff; 3];
    let mut r = Resolver::new(8, 19, &bytes, &mut used, 190).unwrap();
    for n in 0..19 {
        assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(n));
    }
    assert_eq!(r.lookup_steps(), 190);
    assert_eq!(r.finish(), 0);
    drop(r);
    assert_eq!(used, [0xff, 0xff, 0x07]);
}

#[test]
fn exact_work_budget_succeeds_and_one_less_never_consumes_entry() {
    let bytes = table(&[(*b"LIST", 2), (*b"JUNK", 3)]);
    let mut used = [0];
    let mut r = Resolver::new(8, 2, &bytes, &mut used, 2).unwrap();
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(3));
    assert_eq!(r.lookup_steps(), 2);
    drop(r);
    assert_eq!(used, [2]);
    let mut r = Resolver::new(8, 2, &bytes, &mut used, 1).unwrap();
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Err(Error::LookupBudget));
    assert_eq!(r.lookup_steps(), 1);
    assert_eq!(r.finish(), 2);
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Err(Error::LookupBudget));
    assert_eq!(r.resolve(*b"data", u32::MAX), Ok(8));
    drop(r);
    assert_eq!(used, [0]);
}

#[test]
fn cumulative_budget_counts_already_used_records_and_failed_lookups() {
    let bytes = table(&[(*b"JUNK", 3), (*b"JUNK", 5)]);
    let mut used = [0];
    let mut r = Resolver::new(8, 2, &bytes, &mut used, 4).unwrap();
    assert_eq!(
        r.resolve(*b"NONE", u32::MAX),
        Err(Error::MissingOccurrence { id: *b"NONE" })
    );
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(3));
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Err(Error::LookupBudget));
    assert_eq!(r.lookup_steps(), 4);
    assert_eq!(r.finish(), 1);
}

#[test]
fn all_u64_sizes_are_returned_without_narrowing() {
    let bytes = table(&[(*b"JUNK", u64::MAX)]);
    let mut used = [0];
    let mut r = Resolver::new(u64::MAX, 1, &bytes, &mut used, 1).unwrap();
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(u64::MAX));
    assert_eq!(r.resolve(*b"data", u32::MAX), Ok(u64::MAX));
    assert_eq!(r.finish(), 0);
    assert_eq!(
        checked_padded_end(0, u64::MAX),
        Err(Error::ArithmeticOverflow)
    );
}

#[test]
fn padding_arithmetic_matches_independent_u128_boundary_oracle() {
    for payload in [0, 1, 20, u64::MAX - 9, u64::MAX - 1, u64::MAX] {
        for size in [0, 1, 2, 3, u64::from(u32::MAX), u64::MAX - 1, u64::MAX] {
            let mathematical = u128::from(payload) + u128::from(size) + u128::from(size % 2);
            match u64::try_from(mathematical) {
                Ok(n) => assert_eq!(checked_padded_end(payload, size), Ok(n)),
                Err(_) => assert_eq!(
                    checked_padded_end(payload, size),
                    Err(Error::ArithmeticOverflow)
                ),
            }
        }
    }
}

#[test]
fn errors_preserve_malformed_versus_resource_classification() {
    for error in [
        Error::TableExtent,
        Error::TableBytes,
        Error::ScratchBytes,
        Error::MissingOccurrence { id: *b"JUNK" },
    ] {
        assert_eq!(error.class(), Class::Invalid);
    }
    for error in [
        Error::ArithmeticOverflow,
        Error::HostSizeOverflow,
        Error::LookupBudget,
    ] {
        assert_eq!(error.class(), Class::Limit);
    }
}

fn append_chunk(bytes: &mut Vec<u8>, id: &[u8; 4], raw_size: u32, body: &[u8]) {
    bytes.extend_from_slice(id);
    bytes.extend_from_slice(&raw_size.to_le_bytes());
    bytes.extend_from_slice(body);
    if body.len() % 2 != 0 {
        bytes.push(0);
    }
}

#[test]
fn authored_contiguous_rf64_walk_has_real_odd_padding_and_repeated_ids() {
    // Authored complete finite metadata/container witness; no source read or decode.
    let records = table(&[(*b"JUNK", 3), (*b"LIST", 4), (*b"JUNK", 5)]);
    let mut ds64 = Vec::new();
    ds64.extend_from_slice(&0u64.to_le_bytes()); // root end is fixed below independently.
    ds64.extend_from_slice(&8u64.to_le_bytes());
    ds64.extend_from_slice(&4u64.to_le_bytes());
    ds64.extend_from_slice(&3u32.to_le_bytes());
    ds64.extend_from_slice(&records);
    let mut source = b"RF64\xff\xff\xff\xffWAVE".to_vec();
    append_chunk(&mut source, b"ds64", 64, &ds64);
    append_chunk(&mut source, b"JUNK", u32::MAX, b"abc");
    append_chunk(&mut source, b"LIST", u32::MAX, b"INFO");
    append_chunk(&mut source, b"JUNK", 2, b"pq");
    append_chunk(&mut source, b"JUNK", u32::MAX, b"12345");
    let fmt = [1, 0, 1, 0, 0x80, 0xbb, 0, 0, 0, 0x77, 1, 0, 2, 0, 16, 0];
    append_chunk(&mut source, b"fmt ", 16, &fmt);
    let pcm = [0, 0x80, 0xff, 0xff, 0, 0, 0xff, 0x7f];
    append_chunk(&mut source, b"data", u32::MAX, &pcm);
    let root_size = u64::try_from(source.len() - 8).unwrap();
    source[20..28].copy_from_slice(&root_size.to_le_bytes());
    let layout = TableLayout::new(64, 3).unwrap();
    assert_eq!(layout.table_bytes(), 36);
    let mut scratch = [0xff];
    let mut resolver = Resolver::new(8, 3, &source[48..84], &mut scratch, 9).unwrap();
    let mut cursor = 84usize;
    let expected = [
        (*b"JUNK", 3),
        (*b"LIST", 4),
        (*b"JUNK", 2),
        (*b"JUNK", 5),
        (*b"fmt ", 16),
        (*b"data", 8),
    ];
    for (id, n) in expected {
        assert_eq!(&source[cursor..cursor + 4], &id);
        let raw = u32::from_le_bytes(source[cursor + 4..cursor + 8].try_into().unwrap());
        let actual = resolver.resolve(id, raw).unwrap();
        assert_eq!(actual, n);
        let payload = cursor + 8;
        // Independent host arithmetic, rather than production extent helper.
        cursor = payload + usize::try_from(n).unwrap() + usize::try_from(n % 2).unwrap();
        if id == *b"data" {
            assert_eq!(&source[payload..cursor], &pcm);
        }
    }
    assert_eq!(cursor, source.len());
    assert_eq!(resolver.finish(), 0);
}

#[test]
fn later_data_without_a_table_record_has_missing_authority() {
    let mut r = Resolver::new(8, 0, &[], &mut [], 0).unwrap();
    assert_eq!(r.resolve(*b"data", u32::MAX), Ok(8));
    assert_eq!(
        r.resolve(*b"data", u32::MAX),
        Err(Error::MissingOccurrence { id: *b"data" })
    );
    assert_eq!(r.finish(), 0);
    assert_eq!(r.lookup_steps(), 0);
}

#[test]
fn borrowed_table_needs_no_native_pointer_alignment() {
    let mut storage = vec![0xcc];
    storage.extend_from_slice(&table(&[(*b"JUNK", 0x1234_5678_9abc_def0)]));
    let mut scratch = [0];
    let mut r = Resolver::new(0, 1, &storage[1..], &mut scratch, 1).unwrap();
    assert_eq!(r.resolve(*b"JUNK", u32::MAX), Ok(0x1234_5678_9abc_def0));
    assert_eq!(r.finish(), 0);
}

#[test]
fn ordinary_data_does_not_spend_primary_sentinel_authority() {
    let mut r = Resolver::new(9, 0, &[], &mut [], 0).unwrap();
    assert_eq!(r.resolve(*b"data", 2), Ok(2));
    assert_eq!(r.resolve(*b"data", u32::MAX), Ok(9));
    // This generic lookup result is separate from the caller's contiguous profile.
    assert_eq!(r.finish(), 0);
}
