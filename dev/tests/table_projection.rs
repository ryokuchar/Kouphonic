//! Generated SQL observations; never opens media or a user installation.
use super::*;
use crate::{
    collections::{
        CollectionName,
        selection::{MemberOrder, Source},
    },
    database::tests::seed,
    query::{Direction, Query},
    test_support::Sandbox,
};
fn track(id: i64) -> TrackId {
    TrackId::new(id).unwrap()
}
fn source_fixture(db: &Database) {
    seed(db, 3).unwrap();
    let path: Vec<u8> = r"D:\generated\cover.flac"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    db.c()
        .execute(
            "UPDATE tracks SET original_path=?1,file_bytes=42,modified_ns=7",
            [path],
        )
        .unwrap();
}
#[test]
fn table_authority_exact_songs_filter_membership_and_source_observation() {
    let box_ = Sandbox::new("table-source-sql");
    let db = Database::open(box_.paths.clone()).unwrap();
    source_fixture(&db);
    let songs = db
        .begin_selection_scope(Source::Songs(
            Query::new("artist", Direction::Ascending).unwrap(),
        ))
        .unwrap();
    let first = db.table_source(&songs, track(1)).unwrap();
    assert_eq!((first.size, first.mtime_ns), (42, 7));
    assert!(first.path.is_absolute());
    let excluded = db
        .begin_selection_scope(Source::Songs(
            Query::new("absent", Direction::Ascending).unwrap(),
        ))
        .unwrap();
    assert!(db.table_source(&excluded, track(1)).is_err());
    let stamp = db
        .create_playlist(CollectionName::new("Authority").unwrap())
        .unwrap();
    let stamp = db.append_member(stamp, track(2)).unwrap();
    let members = db
        .begin_selection_scope(Source::Members {
            stamp,
            query: Query::new("", Direction::Ascending).unwrap(),
            order: MemberOrder::Stored,
        })
        .unwrap();
    assert!(db.table_source(&members, track(1)).is_err());
    assert!(db.table_source(&members, track(2)).is_ok());
    // Fresh post-load resolution observes physical source changes; a prior
    // source observation cannot grant a new path/size/mtime permission.
    db.c()
        .execute("UPDATE tracks SET modified_ns=8 WHERE id=1", [])
        .unwrap();
    assert_ne!(first, db.table_source(&songs, track(1)).unwrap());
    db.c()
        .execute("DELETE FROM source_memberships WHERE track_id=1", [])
        .unwrap();
    assert!(db.table_source(&songs, track(1)).is_err());
    db.c()
        .execute("UPDATE tracks SET missing=1 WHERE id=2", [])
        .unwrap();
    assert!(db.table_source(&members, track(2)).is_err());
}
#[test]
fn table_authority_rejects_changed_library_and_collection_content() {
    let box_ = Sandbox::new("table-source-stale");
    let db = Database::open(box_.paths.clone()).unwrap();
    source_fixture(&db);
    let stamp = db
        .create_playlist(CollectionName::new("Stale").unwrap())
        .unwrap();
    let stamp = db.append_member(stamp, track(1)).unwrap();
    let scope = db
        .begin_selection_scope(Source::Members {
            stamp,
            query: Query::new("", Direction::Ascending).unwrap(),
            order: MemberOrder::Sorted,
        })
        .unwrap();
    db.remove_member(stamp, track(1)).unwrap();
    assert!(db.table_source(&scope, track(1)).is_err());
    let songs = db
        .begin_selection_scope(Source::Songs(Query::new("", Direction::Ascending).unwrap()))
        .unwrap();
    db.c()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    assert!(db.table_source(&songs, track(2)).is_err());
}

fn rich_members_fixture(db: &Database, count: usize) -> CollectionStamp {
    seed(db, count).unwrap();
    let draft = db
        .begin_membership_snapshot(crate::collections::SnapshotDestination::CreateQueue(
            CollectionName::new("Rich queue").unwrap(),
        ))
        .unwrap();
    for batch in (1..=count as i64)
        .map(track)
        .collect::<Vec<_>>()
        .chunks(128)
    {
        db.stage_membership_chunk(draft, batch).unwrap();
    }
    db.seal_membership_snapshot(draft).unwrap();
    db.publish_membership_snapshot(draft).unwrap()
}
fn rich_members(
    db: &Database,
    stamp: CollectionStamp,
    after: Option<u64>,
) -> crate::worker::collections::views::Members {
    let mut builder = crate::page::PageBudget::new().reserve().unwrap();
    builder
        .charge_external(0, 128 * std::mem::size_of::<CollectionMember>())
        .unwrap();
    db.rich_members_page(stamp, after, builder).unwrap()
}
#[test]
fn rich_members_physical_chunks_live_predicates_gaps_and_titles() {
    let box_ = Sandbox::new("rich-members-physical");
    let db = Database::open(box_.paths.clone()).unwrap();
    let stamp = rich_members_fixture(&db, 300);
    // A physical gap, an unavailable run, an unregistered track and a retired
    // identity exercise all live predicates before the visible metadata page.
    let stamp = db.remove_member(stamp, track(130)).unwrap();
    db.c()
        .execute("UPDATE tracks SET missing=1 WHERE id<=128", [])
        .unwrap();
    db.c()
        .execute("DELETE FROM source_memberships WHERE track_id=131", [])
        .unwrap();
    db.c()
        .execute("INSERT INTO retired_track_ids VALUES(132)", [])
        .unwrap();
    db.c()
        .execute("DELETE FROM tracks WHERE id=132", [])
        .unwrap();
    db.c()
        .execute("UPDATE tracks SET title='Actual 曲 title' WHERE id=129", [])
        .unwrap();
    db.c()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    let stamp = db.collection_summary(stamp.id).unwrap().stamp;
    let first = rich_members(&db, stamp, None);
    assert_eq!(first.stamp(), stamp);
    assert_eq!(
        (first.inspected(), first.rows().len(), first.next_after()),
        (128, 0, Some(127))
    );
    assert_eq!(first.rich_rows().unwrap().len(), 0);
    let second = rich_members(&db, stamp, first.next_after());
    assert_eq!(
        (second.inspected(), second.rows().len(), second.next_after()),
        (128, 126, Some(256))
    );
    let row = second.rich_rows().unwrap().next().unwrap();
    assert_eq!(
        (row.track(), row.ordinal(), row.title()),
        (track(129), 128, "Actual 曲 title")
    );
    assert_eq!(
        (row.artist(), row.album(), row.date()),
        ("Artist", "Album", "")
    );
    let last = rich_members(&db, stamp, second.next_after());
    assert_eq!(
        (last.inspected(), last.rows().len(), last.next_after()),
        (43, 43, None)
    );
    assert_eq!(last.rows().next().unwrap().track(), track(258));
    // A direct late seek does not reconstruct preceding rich pages.
    assert_eq!(
        rich_members(&db, stamp, Some(298))
            .rows()
            .next()
            .unwrap()
            .track(),
        track(300)
    );
}
#[test]
fn rich_members_metadata_fallback_caps_and_stale_stamps() {
    let box_ = Sandbox::new("rich-members-metadata");
    let db = Database::open(box_.paths.clone()).unwrap();
    let stamp = rich_members_fixture(&db, 3);
    let path: Vec<u8> = r"D:\generated\題名😀.flac"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    db.c()
        .execute(
            "UPDATE tracks SET title='',original_path=?1 WHERE id=1",
            [path],
        )
        .unwrap();
    db.c()
        .execute(
            "UPDATE tracks SET title=?1,artist=?1,album=?1 WHERE id=2",
            ["界".repeat(1000)],
        )
        .unwrap();
    let page = rich_members(&db, stamp, None);
    let rows: Vec<_> = page.rich_rows().unwrap().collect();
    assert_eq!(rows[0].title(), "題名😀");
    assert_eq!(
        rows[1].title().chars().count(),
        crate::page::MAX_TITLE_SCALARS
    );
    assert_eq!(
        rows[1].artist().chars().count(),
        crate::page::MAX_ARTIST_SCALARS
    );
    assert_eq!(
        rows[1].album().chars().count(),
        crate::page::MAX_ALBUM_SCALARS
    );
    assert!(rows[1].title().ends_with('…'));
    assert!(page.string_bytes() <= crate::page::PAGE_RESERVED_BYTES);
    let changed = db.remove_member(stamp, track(3)).unwrap();
    let budget = crate::page::PageBudget::new();
    assert!(
        db.rich_members_page(stamp, None, budget.reserve().unwrap())
            .is_err()
    );
    let mut wrong_generation = changed;
    assert!(
        db.rich_members_page(changed, Some(u64::MAX), budget.reserve().unwrap())
            .is_err()
    );
    wrong_generation.generation =
        crate::collections::MembershipGeneration::new(changed.generation.get() + 1).unwrap();
    assert!(
        db.rich_members_page(wrong_generation, None, budget.reserve().unwrap())
            .is_err()
    );
    db.c()
        .execute("UPDATE library_state SET revision=revision+1", [])
        .unwrap();
    assert!(
        db.rich_members_page(changed, None, budget.reserve().unwrap())
            .is_err()
    );
    assert_eq!(budget.metrics().used_slots, 0);
}
