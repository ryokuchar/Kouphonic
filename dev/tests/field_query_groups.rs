//! Generated group fixtures; no media or existing installations are opened.
use super::*;
use crate::{
    collections::selection::Source,
    database::tests::seed,
    library_fields::projection::RegistryStamp,
    query::{Direction, Query},
    settings::Settings,
    test_support::Sandbox,
};
fn fixture(count: usize) -> (Sandbox, Database) {
    let sandbox = Sandbox::new("field-query-groups");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, count).unwrap();
    db.install_field_registry(&Settings::default()).unwrap();
    // The integration lead registers these in the exact DB12 schema. During
    // isolated module development the fixture also supports absent registration.
    for (name, ddl) in [
        ("field_group_member_insert", GROUP_INSERT_TRIGGER),
        ("field_group_member_delete", GROUP_DELETE_TRIGGER),
    ] {
        let exists: bool = db
            .c()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger' AND name=?1)",
                [name],
                |r| r.get(0),
            )
            .unwrap();
        if !exists {
            db.c().execute_batch(ddl).unwrap();
        }
    }
    db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) SELECT id,1,1,2 FROM tracks",[]).unwrap();
    (sandbox, db)
}
fn value(db: &Database, track: i64, field: &str, index: i64, ordinal: i64, text: &str) {
    db.c().execute("INSERT INTO selected_values(track_id,value_index,field,ordinal,text,family,selector_key,warnings) VALUES(?1,?2,?3,?4,?5,0,'ARTIST',x'')",params![track,index,field,ordinal,text]).unwrap();
}
fn build(db: &Database) {
    let mut build = db.begin_field_groups().unwrap();
    for _ in 0..100 {
        if db
            .rebuild_field_groups_step(&mut build, &AtomicBool::new(false))
            .unwrap()
            .complete
        {
            return;
        }
    }
    panic!("Bounded group fixture did not complete");
}
fn group(db: &Database, field: &str, text: &str) -> i64 {
    db.c()
        .query_row(
            "SELECT id FROM field_groups WHERE field=?1 AND missing=0 AND folded_key=?2",
            params![field, fold_key(text).unwrap()],
            |r| r.get(0),
        )
        .unwrap()
}
#[test]
fn field_query_unicode16_full_default_fold_no_normalization_and_exact_expansion() {
    assert_eq!(caseless::UNICODE_VERSION, (16, 0, 0));
    for (a, b) in [
        ("Straße", "STRASSE"),
        ("Σ", "σ"),
        ("ς", "σ"),
        ("İ", "i\u{307}"),
        ("ﬃ", "ffi"),
    ] {
        assert_eq!(fold_key(a).unwrap(), fold_key(b).unwrap());
    }
    for (a, b) in [("İ", "i"), ("ı", "i"), ("é", "e\u{301}")] {
        assert_ne!(fold_key(a).unwrap(), fold_key(b).unwrap());
    }
    // Independent maximum byte-expansion oracle over every Unicode scalar from
    // the pinned published table, without materializing all strings or keys.
    let mut reaches_three = false;
    for scalar in 1..=0x10ffff {
        let Some(ch) = char::from_u32(scalar) else {
            continue;
        };
        let folded = std::iter::once(ch)
            .default_case_fold()
            .map(char::len_utf8)
            .sum::<usize>();
        assert!(folded <= 3 * ch.len_utf8(), "U+{scalar:X}");
        reaches_three |= folded == 3 * ch.len_utf8();
    }
    assert!(reaches_three);
    let maximal = "ΐ".repeat(2048);
    assert_eq!(maximal.len(), 4096);
    assert_eq!(fold_key(&maximal).unwrap().len(), 12288);
    assert!(fold_key(&(maximal + "a")).is_err());
    assert!(fold_key("bad\0key").is_err());
}
#[test]
fn field_query_unknown_literal_multivalue_collision_and_separate_album_artist() {
    let (_sandbox, db) = fixture(3);
    value(&db, 1, "artist", 0, 0, "Straße");
    value(&db, 1, "artist", 1, 1, "STRASSE");
    value(&db, 1, "artist", 2, 2, "Other");
    value(&db, 2, "artist", 0, 0, "Unknown");
    for track in [1, 2] {
        value(&db, track, "album", 3, 0, "Same album");
        value(
            &db,
            track,
            "album_artist",
            4,
            0,
            if track == 1 { "First" } else { "Second" },
        );
    }
    build(&db);
    db.validate_field_groups().unwrap();
    let folded = group(&db, "artist", "STRASSE");
    assert_eq!(
        db.c()
            .query_row(
                "SELECT track_count FROM field_groups WHERE id=?1",
                [folded],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    assert_eq!(
        db.c()
            .query_row(
                "SELECT label FROM field_groups WHERE id=?1",
                [folded],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        "STRASSE"
    );
    let unknown_literal = group(&db, "artist", "Unknown");
    let unknown_missing: i64 = db
        .c()
        .query_row(
            "SELECT id FROM field_groups WHERE field='artist' AND missing=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(unknown_literal, unknown_missing);
    assert_eq!(
        db.c()
            .query_row(
                "SELECT track_count FROM field_groups WHERE id=?1",
                [group(&db, "album", "Same album")],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        2
    );
    assert_ne!(
        group(&db, "album_artist", "First"),
        group(&db, "album_artist", "Second")
    );
    let scope = db
        .begin_selection_scope(Source::Songs(
            Query::new("", Direction::Ascending)
                .unwrap()
                .in_group(GroupId::new(folded).unwrap()),
        ))
        .unwrap();
    while !db.step_selection_scope(&scope).unwrap().complete {}
    assert_eq!(
        db.c()
            .query_row(
                "SELECT track_id FROM selection_rows WHERE set_id=?1",
                [scope.id],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    let page = db
        .field_group_page(
            FieldId::ARTIST,
            RegistryStamp {
                incarnation: 1,
                presentation_revision: 1,
                extraction_revision: 1,
            },
            None,
            crate::page::PageBudget::new().reserve().unwrap(),
        )
        .unwrap();
    assert_eq!(
        page.rows()
            .iter()
            .filter(|r| r.label() == "Unknown")
            .count(),
        2
    );
    assert!(page.rows().iter().any(|r| r.missing()));
    db.close().unwrap();
}
#[test]
fn field_query_group_stable_ids_full_values_beyond_display_and_cascade_counts() {
    let (_sandbox, db) = fixture(2);
    let prefix = "a".repeat(500);
    value(&db, 1, "artist", 0, 0, &(prefix.clone() + "x"));
    value(&db, 2, "artist", 0, 0, &(prefix.clone() + "y"));
    build(&db);
    let first = group(&db, "artist", &(prefix.clone() + "x"));
    let second = group(&db, "artist", &(prefix + "y"));
    assert_ne!(first, second);
    db.runtime_transaction(|tx| {
        tx.execute("DELETE FROM selected_values WHERE track_id=1", [])?;
        replace_track_groups(tx, TrackId::new(1)?, &AtomicBool::new(false))
    })
    .unwrap();
    assert_eq!(
        db.c()
            .query_row(
                "SELECT track_count FROM field_groups WHERE id=?1",
                [first],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    value(&db, 1, "artist", 0, 0, &("a".repeat(500) + "x"));
    db.runtime_transaction(|tx| {
        replace_track_groups(tx, TrackId::new(1)?, &AtomicBool::new(false))
    })
    .unwrap();
    assert_eq!(group(&db, "artist", &("a".repeat(500) + "x")), first);
    db.c().execute("DELETE FROM tracks WHERE id=2", []).unwrap();
    assert_eq!(
        db.c()
            .query_row(
                "SELECT track_count FROM field_groups WHERE id=?1",
                [second],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    db.validate_field_groups().unwrap();
    db.close().unwrap();
}
#[test]
fn field_query_group_bounded_progress_cancel_failed_transaction_and_corruption_refusal() {
    let (_sandbox, db) = fixture(300);
    let mut build = db.begin_field_groups().unwrap();
    let one = db
        .rebuild_field_groups_step(&mut build, &AtomicBool::new(false))
        .unwrap();
    assert_eq!((one.after, one.inspected, one.complete), (128, 128, false));
    assert!(matches!(
        db.rebuild_field_groups_step(&mut build, &AtomicBool::new(true)),
        Err(LibraryError::ImportCancelled)
    ));
    db.c().execute_batch("CREATE TRIGGER reject_group_fixture BEFORE INSERT ON field_group_members WHEN new.track_id=129 BEGIN SELECT RAISE(ABORT,'fixture failure'); END").unwrap();
    assert!(
        db.rebuild_field_groups_step(&mut build, &AtomicBool::new(false))
            .is_err()
    );
    assert_eq!(build.after, 128);
    assert_eq!(
        db.c()
            .query_row(
                "SELECT count(*) FROM field_group_members WHERE track_id>128",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    db.c()
        .execute_batch("DROP TRIGGER reject_group_fixture")
        .unwrap();
    while !db
        .rebuild_field_groups_step(&mut build, &AtomicBool::new(false))
        .unwrap()
        .complete
    {}
    db.validate_field_groups().unwrap();
    db.c().execute("UPDATE field_groups SET track_count=track_count+1 WHERE id=(SELECT min(id) FROM field_groups)",[]).unwrap();
    assert!(db.validate_field_groups().is_err());
    db.close().unwrap();
}

#[test]
fn group_admission_streams_bounded_preparations_and_preserves_strict_coverage() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::atomic::AtomicUsize;
    let (_sandbox, db) = fixture(80);
    for track in 1..=80 {
        value(&db, track, "artist", 0, 0, "Straße");
        value(&db, track, "artist", 1, 1, "STRASSE");
        value(&db, track, "artist", 2, 2, "Other");
    }
    build(&db);
    let preparations = Arc::new(AtomicUsize::new(0));
    let observed = preparations.clone();
    db.c().authorizer(Some(move |context: AuthContext<'_>| {
        if matches!(context.action, AuthAction::Select) {
            observed.fetch_add(1, Ordering::Relaxed);
        }
        Authorization::Allow
    }));
    db.validate_group_prefix(1).unwrap();
    let prefix_preparations = preparations.swap(0, Ordering::Relaxed);
    db.validate_field_groups().unwrap();
    let full_preparations = preparations.load(Ordering::Relaxed);
    db.c().authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    // Count SELECT authorization events during prepare, including subqueries.
    // A constant bound catches per-member/per-value prepares even when SQLite's
    // VM count is low. Full coverage visits 240 values, the prefix only three.
    assert_eq!(prefix_preparations, full_preparations);
    assert!(full_preparations <= 32, "{full_preparations} SELECT prepares");
    println!("group admission SELECT prepares: prefix={prefix_preparations}, full={full_preparations}");
    let short = fold_key("Straße").unwrap();
    assert_eq!(short, b"strasse");
    assert!(short.capacity() <= 128, "short fold reserved {} bytes", short.capacity());

    for corrupt in [
        // Missing exact ordinal must not pass by matching another occurrence.
        "UPDATE field_group_members SET ordinal=99 WHERE track_id=1 AND field='artist' AND ordinal=0",
        // A valid remaining member cannot hide a coverage hole.
        "DELETE FROM field_group_members WHERE track_id=1 AND field='artist' AND ordinal=2",
        // Unknown must inspect every ordinal, not just ordinal zero.
        "INSERT INTO selected_values(track_id,value_index,field,ordinal,text,family,selector_key,warnings) VALUES(1,3,'album',1,'Late value',0,'ALBUM',x'')",
        // Present rows beyond the interrupted coverage cursor are still strict.
        "UPDATE field_group_members SET ordinal=99 WHERE track_id=80 AND field='artist' AND ordinal=0",
    ] {
        db.c().execute_batch("SAVEPOINT admission_corruption").unwrap();
        db.c().execute(corrupt, []).unwrap();
        assert!(db.validate_group_prefix(1).is_err(), "{corrupt}");
        assert!(db.validate_field_groups().is_err(), "{corrupt}");
        db.c().execute_batch("ROLLBACK TO admission_corruption; RELEASE admission_corruption").unwrap();
    }
    db.validate_field_groups().unwrap();
}


#[test]
fn paging_categories_empty_physical_page_keeps_cursor_without_group_row_backing() {
    let (_sandbox, db) = fixture(130);
    let suffix = "音".repeat(1363);
    for track in 1..=129 { value(&db,track,"artist",0,0,&format!("{track:06}{suffix}")); }
    build(&db);
    db.runtime_transaction(|tx| {
        for track in 1..=128 {
            tx.execute("DELETE FROM selected_values WHERE track_id=?1", [track])?;
            replace_track_groups(tx,TrackId::new(track)?,&AtomicBool::new(false))?;
        }
        Ok(())
    }).unwrap();
    let stamp = RegistryStamp { incarnation:1,presentation_revision:1,extraction_revision:1 };
    let budget = crate::page::PageBudget::new();
    let first = db.field_group_page(FieldId::ARTIST,stamp,None,budget.reserve().unwrap()).unwrap();
    assert_eq!(first.inspected(),128);
    assert!(first.rows().is_empty());
    assert_eq!(budget.metrics().used_slots,1,"Empty payload still retains its original lease");
    let after = first.next_after().unwrap();
    let second = db.field_group_page(FieldId::ARTIST,stamp,Some(after),budget.reserve().unwrap()).unwrap();
    assert_eq!(second.inspected(),2);
    assert_eq!(second.rows().len(),2);
    assert_eq!(second.next_after(),None);
    let known = &second.rows()[0];
    assert!(!known.missing());
    assert_eq!(known.label(),crate::library_fields::projection::cell_text(&format!("000129{suffix}"),192));
    assert_eq!(known.track_count(),1);
    assert!(second.rows()[1].missing());
    assert_eq!(second.rows()[1].label(),"Unknown");
    assert_eq!(second.rows()[1].track_count(),129);
    assert!(db.field_group_page(FieldId::ALBUM,stamp,Some(after),budget.reserve().unwrap()).is_err());
    assert_eq!(budget.metrics().used_slots,2);
    let capacity = first.rows.capacity();
    println!("paging_categories retired_page inspected=128 visible=0 group_row_capacity={capacity} group_row_bytes={}",capacity*std::mem::size_of::<GroupRow>());
    drop(first); drop(second);
    assert_eq!(budget.metrics().used_slots,0);
    assert_eq!(capacity,0,"A physically full retired page has no visible GroupRow payload");
    db.close().unwrap();
}

#[test]
fn paging_categories_catalog_prefix_matches_full_utf8_label_and_stale_refusals() {
    let labels = ["a".repeat(192),"b".repeat(193),"c".repeat(4096),"é".repeat(2048),"音".repeat(1365),"😀".repeat(1024),"literal…".into()];
    let (_sandbox, db) = fixture(labels.len());
    for (index,label) in labels.iter().enumerate() { value(&db,index as i64+1,"artist",0,0,label); }
    build(&db);
    let stamp = RegistryStamp { incarnation:1,presentation_revision:1,extraction_revision:1 };
    let budget = crate::page::PageBudget::new();
    let page = db.field_group_page(FieldId::ARTIST,stamp,None,budget.reserve().unwrap()).unwrap();
    assert_eq!(page.rows().len(),labels.len());
    for label in &labels {
        let id = group(&db,"artist",label);
        let row = page.rows().iter().find(|r|r.id().get()==id).unwrap();
        assert_eq!(row.label(),crate::library_fields::projection::cell_text(label,192));
        assert_eq!(row.track_count(),1);
    }
    let mut stale = stamp; stale.presentation_revision += 1;
    assert!(db.field_group_page(FieldId::ARTIST,stale,None,budget.reserve().unwrap()).is_err());
    assert_eq!(budget.metrics().used_slots,1);
    drop(page);
    assert_eq!(budget.metrics().used_slots,0);
    db.close().unwrap();
}

#[cfg(windows)]
#[test]
fn paging_categories_full_value_link_borrows_text_with_bounded_fold_allocation() {
    use crate::performance_support::allocations;
    let (_sandbox, db) = fixture(2);
    let short = "a".repeat(16);
    let long = "b".repeat(MAX_VALUE_BYTES);
    value(&db,1,"artist",0,0,&short);
    value(&db,2,"artist",0,0,&long);
    build(&db);
    db.c().execute("UPDATE field_group_population SET complete=1",[]).unwrap();
    let revision = db.revision().unwrap();
    let lookup = |track| db.selected_value_group(TrackId::new(track).unwrap(),FieldId::ARTIST,0,revision).unwrap().unwrap();
    // Warm both paths before measuring the same SQL/cache state.
    let a = lookup(1); let b = lookup(2); assert_ne!(a,b);
    let (a2,short_calls,short_bytes) = allocations(||lookup(1));
    let (b2,long_calls,long_bytes) = allocations(||lookup(2));
    assert_eq!((a,b),(a2,b2));
    let delta = long_bytes.checked_sub(short_bytes).unwrap();
    println!("paging_categories link short_calls={short_calls} short_bytes={short_bytes} long_calls={long_calls} long_bytes={long_bytes} growth_bytes={delta}");
    assert!(delta <= 3*(long.len()-short.len()) as u64,"Only the bounded full fold grows with selected text; growth={delta}");
    assert!(db.selected_value_group(TrackId::new(2).unwrap(),FieldId::ARTIST,128,revision).is_err());
    assert!(db.selected_value_group(TrackId::new(2).unwrap(),FieldId::ARTIST,0,revision+1).is_err());
    db.c().execute("DELETE FROM source_memberships WHERE track_id=2",[]).unwrap();
    assert!(db.selected_value_group(TrackId::new(2).unwrap(),FieldId::ARTIST,0,revision).unwrap().is_none());
    db.close().unwrap();
}
