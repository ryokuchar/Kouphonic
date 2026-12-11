//! Synthetic original Database/VFS controls; no media, window or audio device.
use super::*;
use crate::{library_fields::*, settings::Settings, test_support::Sandbox};
use std::sync::atomic::AtomicBool;

fn fixture() -> (Sandbox, Database, crate::query::GroupId) {
    let sandbox = Sandbox::new("sidebar-group-search");
    let db = Database::open(sandbox.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4096).unwrap();
    let settings = Settings::default();
    db.install_field_registry(&settings).unwrap();
    // Distractors have no metadata yet. Only these 260 generated tracks have
    // current Complete snapshots and group memberships, including fold aliases.
    db.c().execute("INSERT INTO track_metadata(track_id,revision,attempted_mapping,attempt_status) SELECT id,1,1,2 FROM tracks WHERE id<=260", []).unwrap();
    db.c().execute("UPDATE tracks SET file_bytes=0,modified_ns=1 WHERE id<=260", []).unwrap();
    let mapping = settings.metadata.registry().unwrap();
    for id in 1..=260 {
        let fields = mapping.fields.iter().map(|definition| {
            let (selector, texts) = if definition.id == FieldId::TITLE {
                ("TITLE", vec![format!("Song {:04} 音 é %_ ", 260-id)])
            } else if definition.id == FieldId::ARTIST {
                ("ARTIST", vec!["Straße".into(), "STRASSE".into()])
            } else { ("", vec![]) };
            SelectedField {
                id: definition.id,
                values: texts.into_iter().enumerate().map(|(ordinal, text)| FieldValue {
                    text,
                    origin: ValueOrigin { family: NativeFamily::Vorbis,
                        selector: NativeSelector::Text { key:selector.into() },
                        id3_version:None, occurrence:ordinal as u32, data_type:None, original_text:None, value_position:None, original_code:None },
                    typed:None, warnings:vec![],
                }).collect(),
            }
        }).collect();
        assert!(db.apply_field_snapshot(&crate::database::fields::SnapshotTarget {
            track:TrackId::new(id).unwrap(), metadata_revision:1,
            object_key:format!("synthetic-{}",id-1).into_bytes(), file_bytes:0, modified_ns:1,
        }, &FieldSnapshot { mapping:mapping.clone(), adapter:FIELD_ADAPTER_ID.into(), fields },
            &AtomicBool::new(false)).unwrap());
    }
    while !db.group_population_step(&AtomicBool::new(false)).unwrap() {}
    db.validate_field_snapshots().unwrap();
    db.validate_group_population().unwrap();
    let id = db.c().query_row("SELECT id FROM field_groups WHERE field='artist' AND folded_key=?1",
        [crate::database::field_groups::fold_key("Straße").unwrap()], |r|r.get(0)).unwrap();
    (sandbox, db, crate::query::GroupId::new(id).unwrap())
}

fn finish(db: &Database, scope: &Scope) -> (usize, usize) {
    let mut candidates = 0;
    let mut scan_chunks = 0;
    for _ in 0..100 {
        let scanning = db.c().query_row("SELECT state=0 FROM selection_sets WHERE id=?1", [scope.id], |r|r.get::<_,bool>(0)).unwrap();
        let p = db.step_selection_scope(scope).unwrap();
        assert!(p.inspected <= 128);
        if scanning { candidates += p.inspected; scan_chunks += 1; }
        if p.complete { return (candidates,scan_chunks); }
    }
    panic!("Bounded scope did not finish");
}

fn rows(db: &Database, scope: &Scope) -> Vec<(i64,u64,bool)> {
    let mut rows = Vec::new();
    let mut after = None;
    loop {
        let page = db.selection_page(scope,scope.id,after).unwrap();
        assert!(page.rows().len() <= 128);
        rows.extend(page.rows().map(|r|(r.track().get(),r.ordinal(),r.checked())));
        after = page.next_after();
        if after.is_none() { return rows; }
    }
}

fn retire(db: &Database, scope: Scope) {
    db.retire_selection_set(scope.id).unwrap();
    while db.cleanup_selection_chunk().unwrap().pending {}
}

#[test]
fn sidebar_group_search_candidates_are_group_bounded_and_match_full_scan() {
    let (_sandbox,db,group) = fixture();
    let mut measurements = Vec::new();
    for direction in [Direction::Ascending,Direction::Descending] {
        for (search,count) in [("",260),("sOnG 00",100),("音 é %_ ",260),("É",0),("e\u{301}",0),(" ",260),("%_",260),("STRASSE",260),("straße",260),("missing",0)] {
            let query = Query::for_field(search,FieldId::TITLE,direction).unwrap().in_group(group);
            // Independent complete-track SELECT uses the original predicate
            // and full sort keys; it never reads the candidate statement.
            let order = if direction==Direction::Ascending {"ASC"} else {"DESC"};
            // Title descending reverses both full keys and the ID tie.
            let sql = format!("SELECT tracks.id FROM tracks WHERE missing=0 AND ({}) AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id) ORDER BY {} {order},tracks.id {order}",
                query.predicate_sql("tracks","?1"),field_sort_key_sql(FieldId::TITLE));
            let expected = db.c().prepare(&sql).unwrap().query_map([query.search()],|r|r.get::<_,i64>(0)).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
            assert_eq!(expected.len(),count);
            let scope = db.begin_selection_scope(Source::Songs(query)).unwrap();
            let work = finish(&db,&scope);
            let actual = rows(&db,&scope);
            assert_eq!(actual.iter().map(|r|r.0).collect::<Vec<_>>(),expected);
            assert!(actual.iter().enumerate().all(|(rank,row)|row.1==rank as u64 && !row.2));
            db.validate_selection_scratch().unwrap();
            retire(&db,scope);
            measurements.push(work);
        }
    }
    println!("sidebar_group_search library=4096 members=260 scans={measurements:?}");
    db.close().unwrap();
    assert!(measurements.iter().all(|&(candidates,chunks)|candidates==260 && chunks==3),"Only group candidates should be scanned: {measurements:?}");
}

#[test]
fn sidebar_group_search_chunk_failure_retries_original_cursor_and_checks() {
    let (_sandbox,db,group) = fixture();
    let scope = db.begin_selection_scope(Source::Songs(Query::for_field("音",FieldId::TITLE,Direction::Ascending).unwrap().in_group(group))).unwrap();
    let first = db.step_selection_scope(&scope).unwrap();
    assert_eq!((first.inspected,first.rows),(128,128));
    let receipt = || db.c().query_row("SELECT scan_after,row_count,state FROM selection_sets WHERE id=?1", [scope.id], |r|Ok((r.get::<_,i64>(0)?,r.get::<_,u64>(1)?,r.get::<_,i64>(2)?))).unwrap();
    let before = receipt();
    db.c().execute_batch("CREATE TEMP TRIGGER sidebar_search_failure BEFORE INSERT ON selection_rows WHEN new.track_id=200 BEGIN SELECT RAISE(ABORT,'synthetic group chunk failure'); END").unwrap();
    assert!(db.step_selection_scope(&scope).is_err());
    assert_eq!(receipt(),before);
    assert!(db.c().is_autocommit());
    assert_eq!(db.c().query_row("SELECT count(*) FROM selection_rows WHERE set_id=?1 AND track_id>128",[scope.id],|r|r.get::<_,usize>(0)).unwrap(),0);
    db.c().execute_batch("DROP TRIGGER sidebar_search_failure").unwrap();
    finish(&db,&scope);
    db.set_selection_checked(&scope,TrackId::new(200).unwrap(),true,None).unwrap();
    assert_eq!(rows(&db,&scope).iter().filter(|r|r.2).map(|r|r.0).collect::<Vec<_>>(),[200]);
    db.validate_selection_scratch().unwrap();
    db.c().execute("UPDATE library_state SET revision=revision+1",[]).unwrap();
    assert!(db.step_selection_scope(&scope).is_err());
    assert!(db.selection_page(&scope,scope.id,None).is_err());
    db.close().unwrap();
}

#[test]
fn sidebar_group_search_sparse_exact_page_and_missing_group_keep_id_cursors() {
    let (_sandbox, db, _) = fixture();
    let mapping = Settings::default().metadata.registry().unwrap();
    // A second current snapshot creates 128 members at odd, nonordinal IDs.
    // The existing Unknown group retains the other 132 complete tracks.
    for id in (1..=255).step_by(2) {
        let track = TrackId::new(id).unwrap();
        let set = crate::database::fields::stored::read(db.c(), track).unwrap();
        let mut fields = mapping.fields.iter().map(|definition| {
            set.fields.iter().find(|f|f.selected.id==definition.id).unwrap().selected.clone()
        }).collect::<Vec<_>>();
        let mut value = fields.iter().find(|f|f.id==FieldId::ARTIST).unwrap().values[0].clone();
        value.text = "Needle 音".into();
        value.origin.selector = NativeSelector::Text {key:"GENRE".into()};
        fields.iter_mut().find(|f|f.id==FieldId::GENRE).unwrap().values = vec![value];
        let revision = db.c().query_row("SELECT revision FROM track_metadata WHERE track_id=?1",[id],|r|r.get(0)).unwrap();
        assert!(db.apply_field_snapshot(&crate::database::fields::SnapshotTarget {
            track, metadata_revision:revision,
            object_key:format!("synthetic-{}",id-1).into_bytes(), file_bytes:0, modified_ns:1,
        }, &FieldSnapshot {mapping:mapping.clone(),adapter:FIELD_ADAPTER_ID.into(),fields},
            &AtomicBool::new(false)).unwrap());
    }
    db.validate_field_snapshots().unwrap();
    db.validate_group_population().unwrap();
    let group = |missing| crate::query::GroupId::new(db.c().query_row(
        "SELECT id FROM field_groups WHERE field='genre' AND missing=?1",[missing],|r|r.get(0)).unwrap()).unwrap();
    let scope = db.begin_selection_scope(Source::Songs(Query::for_field("needle 音",FieldId::TITLE,Direction::Ascending).unwrap().in_group(group(false)))).unwrap();
    assert_eq!(finish(&db,&scope),(128,2));
    let cursor = db.c().query_row("SELECT scan_after FROM selection_sets WHERE id=?1",[scope.id],|r|r.get::<_,i64>(0)).unwrap();
    assert_eq!(cursor,255,"Continuation uses the last stable ID, not the physical count");
    assert_eq!(rows(&db,&scope).iter().map(|r|r.0).collect::<Vec<_>>(),(1..=255).rev().filter(|id|id%2==1).collect::<Vec<_>>());
    retire(&db,scope);
    let scope = db.begin_selection_scope(Source::Songs(Query::for_field("no match",FieldId::TITLE,Direction::Ascending).unwrap().in_group(group(true)))).unwrap();
    assert_eq!(finish(&db,&scope),(132,2));
    assert!(rows(&db,&scope).is_empty());
    db.validate_selection_scratch().unwrap();
    retire(&db,scope);
    db.close().unwrap();
}
