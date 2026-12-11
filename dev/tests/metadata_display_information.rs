use crate::ui::information_ui as information;
use kouphonic::library_fields::{
    FieldId, FieldRegistry,
    information::{Budget, Information, Value},
};
use slint::Model;
fn sample(text: &str) -> Information {
    Information {
        admission: Budget::default().reserve().unwrap(),
        track: kouphonic::query::TrackId::new(1).unwrap(),
        revision: 1,
        database: 1,
        source: kouphonic::metadata::artwork::SourceObservation {
            object_key: vec![1],
            size: 1,
            mtime_ns: 1,
        },
        roles: Default::default(),
        values: vec![Value::project(FieldId::COMPOSER, 0, text)],
    }
}
#[test]
fn metadata_display_remapped_roles_keep_selected_text() {
    let registry = FieldRegistry::default();
    for text in ["3/nope", "3/2", "3/+4", "003/12", "-0.125", "Side A 雪"] {
        let mut info = sample(text);
        info.roles.fields[2] = Some(FieldId::COMPOSER);
        let rows = information::rows(&info, &registry, "scope").unwrap();
        let projected = rows.row_data(2).unwrap().values.row_data(0).unwrap();
        assert_eq!(projected.text, text);
        assert_eq!(projected.ordinal, 0);
        assert!(projected.linked);
    }
}
#[test]
fn metadata_display_information_text_values_share_field_credentials() {
    let registry = FieldRegistry::default();
    let mut info = sample("音楽");
    info.values.extend(
        (1..128).map(|ordinal| Value::project(FieldId::COMPOSER, ordinal, "音楽")),
    );
    let (rows, calls, bytes) = crate::performance_support::allocations(|| {
        information::rows(&info, &registry, "scope").unwrap()
    });
    let projected = rows.row_data(4).unwrap().values;
    let single = sample("音楽");
    let (_, single_calls, single_bytes) = crate::performance_support::allocations(|| {
        information::rows(&single, &registry, "scope").unwrap()
    });
    println!(
        "INFORMATION_VALUES calls={calls} bytes={bytes} single_calls={single_calls} single_bytes={single_bytes}"
    );
    assert_eq!(projected.row_count(), 128);
    // Additional text needs one allocation; allow eight vector growth requests.
    // Measure surrounding fixed model overhead rather than assuming its cost.
    assert!(
        calls <= single_calls + 127 + 8,
        "Extra values must not copy credentials or intermediate text: {single_calls} -> {calls}"
    );
    let field_token = projected.row_data(0).unwrap().field;
    for ordinal in 0..projected.row_count() {
        let value = projected.row_data(ordinal).unwrap();
        assert_eq!(value.text, "音楽");
        assert_eq!(value.field, "11");
        assert_eq!(value.field.as_str().as_ptr(), field_token.as_str().as_ptr());
        assert_eq!(value.scope, "scope");
        assert_eq!(value.ordinal, ordinal as i32);
        assert!(value.linked);
    }
}

#[test]
fn metadata_display_sql_uses_bounded_committed_text_for_every_numeric_role() {
    use crate::database::Database;
    use kouphonic::library_fields::information::VALUE_PREFIX;
    let raw = format!("003/{}雪", "x".repeat(VALUE_PREFIX));
    for role in 2..=5 {
        Database::with_information_numeric_case(role, &raw, Some(2), |info, registry| {
            let pairs = information::rows(info, registry, "sql-prefix").unwrap()
                .row_data(0).unwrap().values;
            let value = pairs.row_data(role - 2).unwrap();
            assert_eq!(value.text, info.values.iter().find(|v| v.field == FieldId::COMPOSER).unwrap().text);
            assert!(value.text.ends_with('…'));
            assert_eq!(value.field, "11");
            assert!(value.linked);
            assert_eq!(value.scope, "sql-prefix");
        });
    }
}
