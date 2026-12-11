//! Generated isolated application roots; no media, endpoint or user data.
use super::*;
use crate::{database::tests::seed, query::TrackId, settings::Settings, test_support::Sandbox};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) fn fixture(count: usize, unique: bool) -> (Sandbox, Database, RegistryStamp) {
    use crate::library_fields::{
        FieldSnapshot, FieldValue, NativeFamily, NativeSelector, SelectedField, ValueOrigin,
    };
    let sandbox = Sandbox::new("bulk-group-store");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    seed(&db, count).unwrap();
    let settings = Settings::default();
    db.install_field_registry(&settings).unwrap();
    db.seed_group_metadata_fixture();
    // Generated observations only; no files are read. A current Complete
    // snapshot owns its selected values, projections and per-field receipts.
    db.c().execute("UPDATE tracks SET file_bytes=0,modified_ns=1",[]).unwrap();
    let mapping = settings.metadata.registry().unwrap();
    for n in 1..=count {
        let fields = mapping.fields.iter().map(|definition| {
            let (selector,texts) = if definition.id == FieldId::TITLE {
                // Preserve reverse title order and every third blank through
                // real text, rather than fabricated noncanonical sort bytes.
                ("TITLE",if n%3==0 {vec![]} else {vec![format!("Title {:08}",count-n)]})
            } else if definition.id == FieldId::ARTIST {
                let mut texts = if unique {vec![format!("Group {n:05}")]}
                    else if n<count {vec![if n<=2 {"A".into()} else {"B".into()}]}
                    else {vec![]};
                if !unique && n==2 {texts.push("B".into());}
                ("ARTIST",texts)
            } else {("",vec![])};
            SelectedField {
                id: definition.id,
                values: texts.into_iter().enumerate().map(|(ordinal,text)| FieldValue {
                    text,
                    origin: ValueOrigin {
                        family: NativeFamily::Vorbis,
                        selector: NativeSelector::Text {key:selector.into()},
                        id3_version:None,occurrence:ordinal as u32,data_type:None,original_text:None, value_position:None, original_code:None,
                    },
                    typed:None,warnings:vec![],
                }).collect(),
            }
        }).collect();
        assert!(db.apply_field_snapshot(
            &crate::database::fields::SnapshotTarget {
                track:TrackId::new(n as i64).unwrap(),metadata_revision:1,
                object_key:format!("synthetic-{}",n-1).into_bytes(),file_bytes:0,modified_ns:1,
            },
            &FieldSnapshot {mapping:mapping.clone(),adapter:crate::library_fields::FIELD_ADAPTER_ID.into(),fields},
            &AtomicBool::new(false),
        ).unwrap());
    }
    while !db.group_population_step(&AtomicBool::new(false)).unwrap() {}
    (
        sandbox,
        db,
        RegistryStamp {
            incarnation: 7,
            presentation_revision: 1,
            extraction_revision: 1,
        },
    )
}

#[test]
fn group_fixture_current_receipts_reopen_and_incomplete_input_stays_refused() {
    use crate::library_fields::snapshot::{ExtractionBasis,FieldState};
    let sandbox=Sandbox::new("group-fixture-legacy-refusal");
    let db=Database::open(sandbox.paths.clone()).unwrap();
    seed(&db,1).unwrap();
    db.install_field_registry(&Settings::default()).unwrap();
    db.seed_group_metadata_fixture();
    db.c().execute("INSERT INTO selected_values(track_id,value_index,field,ordinal,text,family,selector_key,warnings) VALUES(1,0,'artist',0,'A',0,'ARTIST',x'')",[]).unwrap();
    let registry=Settings::default().metadata.registry().unwrap();
    let configured:Vec<_>=registry.fields.iter().filter(|field| ExtractionBasis::capture(&registry,field.id).unwrap().configured_empty()).map(|field|field.id).collect();
    assert_eq!(configured,vec![FieldId::LYRICS]);
    assert_eq!(db.c().query_row("SELECT count(*) FROM field_snapshots",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    let before:(i64,bool,i64,i64,Vec<u8>)=db.c().query_row("SELECT after_track,complete,(SELECT count(*) FROM field_groups),(SELECT revision FROM library_state WHERE singleton=1),CAST((SELECT text FROM selected_values WHERE track_id=1) AS BLOB) FROM field_group_population",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap();
    assert!(matches!(db.runtime_transaction(|tx| super::super::fields::configure_track(tx,&registry,TrackId::new(1).unwrap())),Err(LibraryError::InvalidImport)));
    assert!(matches!(db.group_population_step(&AtomicBool::new(false)),Err(LibraryError::InvalidImport)));
    assert!(db.c().is_autocommit());
    let after:(i64,bool,i64,i64,Vec<u8>)=db.c().query_row("SELECT after_track,complete,(SELECT count(*) FROM field_groups),(SELECT revision FROM library_state WHERE singleton=1),CAST((SELECT text FROM selected_values WHERE track_id=1) AS BLOB) FROM field_group_population",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap();
    assert_eq!(before,after);
    db.close().unwrap();

    let (sandbox,db,_)=fixture(4,false);
    db.validate_field_snapshots().unwrap();
    db.validate_group_population().unwrap();
    let set=super::super::fields::stored::read(db.c(),TrackId::new(2).unwrap()).unwrap();
    let artist=set.fields.iter().find(|field|field.basis.field==FieldId::ARTIST).unwrap();
    assert_eq!(artist.state,FieldState::MediaComplete);
    assert_eq!(artist.selected.values.iter().map(|value|value.text.as_str()).collect::<Vec<_>>(),["A","B"]);
    assert_eq!(artist.selected.values.iter().map(|value|value.origin.occurrence).collect::<Vec<_>>(),[0,1]);
    let receipt=artist.receipt.as_ref().unwrap();
    assert_eq!((receipt.object_key.as_slice(),receipt.file_bytes,receipt.modified_ns),(b"synthetic-1".as_slice(),0,1));
    let lyrics=set.fields.iter().find(|field|field.basis.field==FieldId::LYRICS).unwrap();
    assert_eq!(lyrics.state,FieldState::ConfiguredEmpty);
    assert!(lyrics.receipt.is_none() && lyrics.selected.values.is_empty());
    db.close().unwrap();
    let db=Database::open(sandbox.paths.clone()).unwrap();
    db.validate_field_snapshots().unwrap();
    db.validate_group_population().unwrap();
    assert_eq!(super::super::fields::stored::read(db.c(),TrackId::new(2).unwrap()).unwrap(),set);
    db.close().unwrap();
}
pub(crate) fn open(db: &Database, stamp: RegistryStamp) -> GroupScope {
    let source = db
        .group_source(FieldId::ARTIST, stamp, db.revision().unwrap(), 1)
        .unwrap();
    let mut scope = db.group_open_scope(source).unwrap();
    for _ in 0..1000 {
        let p = db.group_scope_step(&mut scope).unwrap();
        assert!(p.inspected <= 128);
        if p.complete {
            return scope;
        }
    }
    panic!("scope failed to finish")
}
fn capture_all(db: &Database, scope: &GroupScope) -> GroupCapture {
    let mut after = -1;
    loop {
        let (next, n, _) = db.group_all_step(scope, after, true).unwrap();
        assert!(n <= 128);
        after = next;
        if n < 128 {
            break;
        }
    }
    let mut c = db.group_open_capture(scope, None).unwrap();
    while !db.group_capture_step(&mut c).unwrap().complete {}
    c
}
fn union(db: &Database, c: &mut GroupCapture) -> Vec<i64> {
    db.group_admit(c, 77).unwrap();
    for _ in 0..2000 {
        let (n, done) = db.group_union_step(c).unwrap();
        assert!(n <= 128);
        if done {
            break;
        }
    }
    assert!(c.union_complete);
    let mut s = db
        .c()
        .prepare("SELECT track_id FROM bulk_group_order WHERE set_id=?1 ORDER BY ordinal")
        .unwrap();
    s.query_map([c.id], |r| r.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}
#[test]
fn bulk_store_canonical_order_overlap_unknown_and_bounded_capture() {
    let (_s, db, stamp) = fixture(4, false);
    let scope = open(&db, stamp);
    let mut c = capture_all(&db, &scope);
    let actual = union(&db, &mut c);
    let mut expected = Vec::new();
    let groups: Vec<i64> = {
        let mut s = db
            .c()
            .prepare("SELECT group_id FROM bulk_group_rows WHERE set_id=?1 ORDER BY ordinal")
            .unwrap();
        s.query_map([c.id], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    for id in groups {
        let query = Query::for_field("", FieldId::TITLE, Direction::Ascending)
            .unwrap()
            .in_group(GroupId::new(id).unwrap());
        let sorted = db
            .begin_selection_scope(crate::collections::selection::Source::Songs(query))
            .unwrap();
        while !db.step_selection_scope(&sorted).unwrap().complete {}
        let ids: Vec<i64> = {
            let mut s = db
                .c()
                .prepare("SELECT track_id FROM selection_rows WHERE set_id=?1 ORDER BY ordinal")
                .unwrap();
            s.query_map([sorted.id], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        for id in ids {
            if !expected.contains(&id) {
                expected.push(id);
            }
        }
        db.retire_selection_set(sorted.id).unwrap();
        while db.cleanup_selection_chunk().unwrap().pending {}
    }
    assert_eq!(actual, expected);
    assert_eq!(actual, vec![2, 1, 3, 4]);
}
#[test]
fn bulk_store_offscreen_cow_all_cancel_prefix_and_four_physical_owners() {
    let (_s, db, stamp) = fixture(260, true);
    let scope = open(&db, stamp);
    assert_eq!(db.group_summary(scope.id).unwrap().count, 260);
    let ids: Vec<i64> = {
        let mut s = db
            .c()
            .prepare("SELECT group_id FROM bulk_group_rows WHERE set_id=?1 ORDER BY ordinal")
            .unwrap();
        s.query_map([scope.id], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    for i in [0, 128, 259] {
        db.group_click(&scope, GroupId::new(ids[i]).unwrap(), true)
            .unwrap();
    }
    let mut c = db.group_open_capture(&scope, None).unwrap();
    assert!(!db.group_capture_step(&mut c).unwrap().complete);
    db.group_click(&scope, GroupId::new(ids[259]).unwrap(), false)
        .unwrap();
    db.group_all_step(&scope, -1, false).unwrap();
    while !db.group_capture_step(&mut c).unwrap().complete {}
    assert_eq!(db.group_summary(c.id).unwrap().count, 3);
    assert_eq!(db.group_summary(scope.id).unwrap().checked, 1);
    db.group_retire_set(c.id).unwrap();
    let _a = db.group_open_scope(scope.source.clone()).unwrap();
    let _b = db.group_open_scope(scope.source.clone()).unwrap();
    assert!(db.group_open_scope(scope.source.clone()).is_err()); // retired capture still occupies its slot
    let (n, _) = db.group_reclaim().unwrap();
    assert!(n <= 128);
    assert!(db.group_open_scope(scope.source.clone()).is_ok());
}
#[test]
fn bulk_store_stale_phase_and_cleanup_keep_main_head_unchanged() {
    let (_s, db, stamp) = fixture(260, true);
    let scope = open(&db, stamp);
    let mut c = capture_all(&db, &scope);
    db.group_admit(&c, 0).unwrap();
    db.group_union_step(&mut c).unwrap();
    db.group_union_step(&mut c).unwrap();
    db.c()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    assert!(db.group_union_step(&mut c).is_err());
    db.group_retire_set(c.id).unwrap();
    db.group_retire_set(scope.id).unwrap();
    let mut removed = 0;
    loop {
        let (n, pending) = db.group_reclaim().unwrap();
        assert!(n <= 128);
        removed += n;
        if !pending {
            break;
        }
    }
    assert!(removed >= 520);
    assert_eq!(db.collection_state().unwrap().selected_queue, None);
}
#[test]
fn bulk_store_pinned_file_temp_vfs_route_cap_and_no_memory_fallback() {
    let sandbox = Sandbox::new("bulk-group-temp-route");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    let policy = db.group_scratch_init().unwrap();
    assert!(policy.page_size > 0);
    assert_eq!(
        policy.max_pages * policy.page_size,
        super::super::MAX_STARTUP_DATABASE_BYTES
    );
    let options: Vec<String> = {
        let mut q = db.c().prepare("PRAGMA compile_options").unwrap();
        q.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    println!(
        "selected runtime TEMP configuration: {:?}",
        options
            .iter()
            .filter(|o| o.contains("TEMP_STORE"))
            .collect::<Vec<_>>()
    );
    assert!(!options.iter().any(|o| o == "TEMP_STORE=3"));
    let metrics = db.vfs_metrics();
    let before = metrics.temp_attempts.load(Ordering::Acquire);
    let pages: u64 = db
        .c()
        .query_row("PRAGMA temp.page_count", [], |r| r.get(0))
        .unwrap();
    let cap = pages + 32;
    let actual: u64 = db
        .c()
        .query_row(&format!("PRAGMA temp.max_page_count={cap}"), [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(actual, cap);
    db.c()
        .execute(
            "INSERT INTO bulk_group_sets(id,kind,state) VALUES(1,1,2)",
            [],
        )
        .unwrap();
    let key = vec![1u8; 49184];
    let mut refused = false;
    for id in 1..100 {
        let result = db.runtime_transaction(|tx| {
            tx.execute(
                "INSERT INTO bulk_group_member_order VALUES(1,?1,0,?2)",
                params![id, key],
            )?;
            Ok(())
        });
        if let Err(error) = result {
            assert!(
                matches!(error,LibraryError::Sql(ref e) if e.sqlite_error_code()==Some(rusqlite::ErrorCode::DiskFull))
            );
            let kept: i64 = db
                .c()
                .query_row("SELECT count(*) FROM bulk_group_member_order", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(kept, id - 1);
            refused = true;
            break;
        }
    }
    assert!(refused);
    assert!(
        metrics.temp_attempts.load(Ordering::Acquire) > before,
        "actual FILE TEMP xOpen required"
    );
    assert_eq!(metrics.denied_paths.load(Ordering::Acquire), 0);
    let temp_files = std::fs::read_dir(sandbox.paths.sqlite_temp_dir())
        .unwrap()
        .count();
    assert!(
        temp_files > 0,
        "generated scratch must be routed below installation root"
    );
    assert!(db.c().is_autocommit());
    db.close().unwrap();
    assert_eq!(
        std::fs::read_dir(sandbox.paths.sqlite_temp_dir())
            .unwrap()
            .count(),
        0
    );
    println!(
        "pinned SQLite {}; temp page_size={} cap_pages={} FILE VFS route observed; SQLITE_FULL and close cleanup verified",
        rusqlite::version(),
        policy.page_size,
        cap
    );
}

#[test]
fn bulk_store_empty_physical_member_chunks_keep_continuation() {
    let (_s, db, stamp) = fixture(260, false);
    db.c()
        .execute("UPDATE tracks SET missing=1 WHERE id BETWEEN 3 AND 130", [])
        .unwrap();
    let scope = open(&db, stamp);
    let mut c = capture_all(&db, &scope);
    let ids = union(&db, &mut c);
    assert_eq!(ids.len(), 132);
    assert!(ids.contains(&131));
    assert!(ids.contains(&259));
    assert!(ids.contains(&260));
    assert!(!ids.contains(&130));
}
#[test]
fn bulk_store_all_implemented_access_paths_are_indexed() {
    let (_s, db, stamp) = fixture(4, false);
    let scope = open(&db, stamp);
    let c = capture_all(&db, &scope);
    let queries = [
        "SELECT checked FROM bulk_group_rows WHERE set_id=1 AND group_id=1",
        "SELECT group_id,ordinal FROM bulk_group_rows WHERE set_id=1 AND ordinal>0 ORDER BY ordinal LIMIT 128",
        "SELECT group_id,ordinal,CASE WHEN frozen_epoch=2 THEN frozen_checked ELSE checked END FROM bulk_group_rows WHERE set_id=1 AND ordinal>0 ORDER BY ordinal LIMIT 128",
        "SELECT group_id,ordinal FROM bulk_group_rows WHERE set_id=2 AND ordinal>0 ORDER BY ordinal LIMIT 1",
        "SELECT track_id FROM field_group_members INDEXED BY field_group_members_order WHERE group_id=1 AND track_id>0 ORDER BY track_id LIMIT 128",
        "SELECT track_id FROM bulk_group_member_order INDEXED BY bulk_group_member_sort WHERE set_id=2 ORDER BY blank,sort_key,track_id LIMIT 128",
        "SELECT track_id,ordinal FROM bulk_group_order WHERE set_id=2 AND ordinal>0 ORDER BY ordinal LIMIT 128",
        "SELECT track_id,ordinal,random_key FROM bulk_group_order WHERE set_id=2 AND ordinal>0 AND x'' IS NOT NULL ORDER BY ordinal LIMIT 128",
        "SELECT track_id,ordinal,random_key FROM bulk_group_order INDEXED BY bulk_group_random_order WHERE set_id=2 AND (random_key,ordinal)>(x'',-1) ORDER BY random_key,ordinal LIMIT 128",
        "DELETE FROM bulk_group_member_order WHERE set_id=2 AND track_id IN (SELECT track_id FROM bulk_group_member_order WHERE set_id=2 ORDER BY track_id LIMIT 128)",
        "DELETE FROM bulk_group_order WHERE set_id=2 AND track_id IN (SELECT track_id FROM bulk_group_order WHERE set_id=2 ORDER BY track_id LIMIT 128)",
        "SELECT group_id,checked FROM bulk_group_rows WHERE set_id=2 ORDER BY group_id LIMIT 128",
    ];
    for sql in queries {
        let mut s = db
            .c()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let details = s
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(
            details
                .iter()
                .all(|s| !s.contains("TEMP B-TREE") && !s.starts_with("SCAN ")),
            "{sql}: {details:?}"
        );
    }
    // Point key/availability admission is the same prepared SQL as production.
    let key = super::super::collection_selection::field_sort_key_sql(FieldId::TITLE);
    let q = Query::for_field("", FieldId::TITLE, Direction::Ascending)
        .unwrap()
        .in_group(GroupId::new(1).unwrap());
    let sql = format!(
        "EXPLAIN QUERY PLAN INSERT INTO bulk_group_member_order(set_id,track_id,blank,sort_key) SELECT 2,id,(substr({key},1,1)=x'00'),{key} FROM tracks WHERE id=1 AND missing=0 AND ({}) AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id)",
        q.predicate_sql("tracks", "''")
    );
    let mut s = db.c().prepare(&sql).unwrap();
    let details = s
        .query_map([], |r| r.get::<_, String>(3))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(
        details
            .iter()
            // Query's registry-exists branch scans the admitted singleton only.
            // Every scalable track/value/member/key/source relation must seek.
            .all(|s| !s.contains("TEMP B-TREE")
                && (!s.starts_with("SCAN ") || s == "SCAN field_registry")),
        "{details:?}"
    );
    assert!(db.group_capture_ready(&c).is_ok());
}
#[test]
fn bulk_store_exact_document_currency_and_dual_cleanup_error() {
    let (_s, db, stamp) = fixture(4, false);
    let mut scope = open(&db, stamp);
    let mut document: serde_json::Value = serde_json::from_slice(&scope.source.document).unwrap();
    document["bulk_test_same_counter_replacement"] = serde_json::Value::Bool(true);
    db.c()
        .execute(
            "UPDATE field_registry SET document=?1",
            [serde_json::to_vec(&document).unwrap()],
        )
        .unwrap();
    assert!(db.check_group_source(&scope.source).is_err());
    db.c()
        .execute(
            "UPDATE field_registry SET document=?1",
            [scope.source.document.as_ref()],
        )
        .unwrap();
    db.group_retire_set(scope.id).unwrap();
    scope = db.group_open_scope(scope.source.clone()).unwrap();
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
    db.c()
        .authorizer(Some(|context: AuthContext<'_>| match context.action {
            AuthAction::Insert {
                table_name: "bulk_group_rows",
                ..
            }
            | AuthAction::Transaction {
                operation: TransactionOperation::Rollback,
            } => Authorization::Deny,
            _ => Authorization::Allow,
        }));
    let error = db.group_scope_step(&mut scope).unwrap_err();
    assert!(matches!(
        error,
        LibraryError::RuntimeCleanup {
            primary: Some(_),
            cleanup: Some(_)
        }
    ));
    db.c()
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    if !db.c().is_autocommit() {
        db.c().execute_batch("ROLLBACK").unwrap();
    }
}
