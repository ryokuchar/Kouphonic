//! Frozen query text sharing and exact filter/order semantics; no I/O.
use super::*;

#[test]
fn collection_search_models_clones_and_sort_share_full_text() {
    let text = "A日本語_ %".repeat(256);
    let original = Query::for_field(&text, FieldId::ARTIST, Direction::Ascending)
        .unwrap()
        .in_group(GroupId::new(7).unwrap());
    let cloned = original.clone();
    let ordered = original.with_field_order(FieldId::ALBUM, Direction::Descending);
    assert!(Arc::ptr_eq(
        original.search.as_ref().unwrap(),
        cloned.search.as_ref().unwrap()
    ));
    assert!(Arc::ptr_eq(
        original.search.as_ref().unwrap(),
        ordered.search.as_ref().unwrap()
    ));
    assert_eq!(ordered.search(), text.to_ascii_lowercase());
    assert_eq!(ordered.group(), original.group());
    assert_eq!(ordered.field(), Some(FieldId::ALBUM));
    assert_eq!(ordered.direction(), Direction::Descending);
    assert_eq!(original.field(), Some(FieldId::ARTIST));
    drop(original);
    drop(cloned);
    assert_eq!(ordered.search(), text.to_ascii_lowercase());
}

#[test]
fn collection_search_models_equivalent_filter_shares_text_and_retains_basis() {
    let original = Query::for_field(" AÉ日本語_% ", FieldId::DATE, Direction::Descending)
        .unwrap()
        .in_group(GroupId::new(9).unwrap());
    let same = original.with_search(" aÉ日本語_% ").unwrap();
    assert_eq!(same, original);
    assert!(Arc::ptr_eq(
        same.search.as_ref().unwrap(),
        original.search.as_ref().unwrap()
    ));
    for text in [" aé日本語_% ", "aÉ日本語_%", "", "\u{65}\u{301}"] {
        let changed = original.with_search(text).unwrap();
        assert_ne!(changed, original);
        assert_eq!(changed.search(), text.to_ascii_lowercase());
        assert_eq!(changed.field(), original.field());
        assert_eq!(changed.column(), original.column());
        assert_eq!(changed.direction(), original.direction());
        assert_eq!(changed.group(), original.group());
    }
    assert_eq!(
        original.with_search("bad\0value"),
        Err(QueryError::EmbeddedNul)
    );
    assert_eq!(
        original.with_search(&"a".repeat(MAX_QUERY_BYTES + 1)),
        Err(QueryError::SearchTooLong)
    );
    assert!(
        original
            .with_search(&"é".repeat(MAX_QUERY_BYTES / 2))
            .is_ok()
    );
    assert_eq!(
        original.with_search(&"é".repeat(MAX_QUERY_BYTES / 2 + 1)),
        Err(QueryError::SearchTooLong)
    );
    let empty = original.with_search("").unwrap();
    assert!(empty.search.is_none());
    assert!(
        empty
            .clone()
            .with_field_order(FieldId::TITLE, Direction::Ascending)
            .search
            .is_none()
    );
}
