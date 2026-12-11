//! Exact deterministic keys across the original persisted chunk boundaries.
use super::*;

#[test]
fn queue_navigation_shuffle_exact_keys_rng_and_chunk_allocations() {
    let (_root, db, mut state) = fixture("queue-navigation-shuffle", 260);
    let p = playlist(&db, &(1..=260).rev().collect::<Vec<_>>());
    let scope = open(&mut state, &db, false);
    let cap = checked(&mut state, &db, scope, &[p]);
    let seed = 0x1234_5678_9abc_def0;
    db.playlist_admit(cap.id, seed).unwrap();
    loop { if db.playlist_union_step(cap.id).unwrap().1 { break; } }
    let mut rng = seed;
    let mut expected = Vec::new();
    for ordinal in 0..260 {
        let mut key = Vec::new();
        for _ in 0..2 {
            rng = rng.wrapping_add(0x9e3779b97f4a7c15);
            let mut x = rng;
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
            key.extend_from_slice(&(x ^ (x >> 31)).to_be_bytes());
        }
        expected.push((260 - ordinal, ordinal, key));
    }
    for (chunk, count) in [128, 128, 4, 0].into_iter().enumerate() {
        let (result, calls, bytes) = crate::performance_support::allocations(|| db.playlist_shuffle_step(cap.id));
        assert_eq!(result.unwrap(), (count, count < 128));
        println!("queue_navigation shuffle chunk={chunk} rows={count} calls={calls} requested_bytes={bytes}");
    }
    let mut stmt = db.action_test_connection().prepare("SELECT track_id,ordinal,random_key FROM playlist_order WHERE set_id=?1 ORDER BY ordinal").unwrap();
    let actual: Vec<(i64, i64, Vec<u8>)> = stmt.query_map([cap.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(actual, expected);
    let (after, saved_rng): (i64, Vec<u8>) = db.action_test_connection().query_row("SELECT shuffle_after,rng FROM playlist_sets WHERE id=?1", [cap.id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(after, 259);
    assert_eq!(saved_rng, rng.to_be_bytes());
    drop(stmt);
    db.playlist_retire(cap.id).unwrap();
    db.playlist_retire(scope.id).unwrap();
    clean(&db);
    db.close().unwrap();
}
