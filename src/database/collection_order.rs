//! Fixed-literal indexed first-occurrence order shared by playlists and groups.
use super::{Database, LibraryError};
use crate::{collections::*, query::TrackId};
use rusqlite::{Transaction, params};

#[derive(Clone, Copy)]
pub(super) enum OrderStore {
    Playlist,
    Group,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct OrderCursor {
    pub after: i64,
    pub key: Vec<u8>,
}
pub(super) fn insert_first(
    tx: &Transaction<'_>,
    store: OrderStore,
    id: i64,
    track: i64,
    count: u64,
) -> Result<u64, LibraryError> {
    if count >= i64::MAX as u64 - 1 {
        return Err(CollectionError::Exhausted.into());
    }
    let sql = match store {
        OrderStore::Playlist => {
            "INSERT OR IGNORE INTO playlist_order(set_id,track_id,ordinal) SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM tracks WHERE id=?2 AND missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id))"
        }
        OrderStore::Group => {
            "INSERT OR IGNORE INTO bulk_group_order(set_id,track_id,ordinal) SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM tracks WHERE id=?2 AND missing=0 AND EXISTS(SELECT 1 FROM source_memberships WHERE track_id=tracks.id))"
        }
    };
    Ok(tx.prepare_cached(sql)?.execute(params![id, track, count])? as u64)
}
fn next_random(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}
pub(super) fn shuffle(
    tx: &Transaction<'_>,
    store: OrderStore,
    id: i64,
    after: i64,
    mut rng: u64,
) -> Result<(i64, u64, usize), LibraryError> {
    let (select, update) = match store {
        OrderStore::Playlist => (
            "SELECT track_id,ordinal FROM playlist_order WHERE set_id=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 128",
            "UPDATE playlist_order SET random_key=?3 WHERE set_id=?1 AND track_id=?2",
        ),
        OrderStore::Group => (
            "SELECT track_id,ordinal FROM bulk_group_order WHERE set_id=?1 AND ordinal>?2 ORDER BY ordinal LIMIT 128",
            "UPDATE bulk_group_order SET random_key=?3 WHERE set_id=?1 AND track_id=?2",
        ),
    };
    // Snapshot one bounded chunk before updating its indexed random keys.
    // Only these raw identities/ordinals are needed; no heap row owner survives.
    let mut rows = [(0i64, 0i64); MAX_MEMBERSHIP_BATCH];
    let mut count = 0;
    {
        let mut s = tx.prepare_cached(select)?;
        let mut query = s.query(params![id, after])?;
        while let Some(row) = query.next()? {
            let slot = rows.get_mut(count).ok_or(LibraryError::InvalidSchema)?;
            *slot = (row.get(0)?, row.get(1)?);
            count += 1;
        }
    }
    let rows = &rows[..count];
    let mut update = tx.prepare_cached(update)?;
    for &(track, _) in rows {
        let mut key = [0; 16];
        key[..8].copy_from_slice(&next_random(&mut rng).to_be_bytes());
        key[8..].copy_from_slice(&next_random(&mut rng).to_be_bytes());
        update.execute(params![id, track, key.as_slice()])?;
    }
    Ok((rows.last().map_or(after, |r| r.1), rng, rows.len()))
}
pub(super) fn feed(
    tx: &Transaction<'_>,
    store: OrderStore,
    id: i64,
    draft: MembershipDraft,
    shuffled: bool,
    cursor: &OrderCursor,
) -> Result<(OrderCursor, usize), LibraryError> {
    let sql = match (store, shuffled) {
        (OrderStore::Playlist, false) => {
            "SELECT track_id,ordinal,random_key FROM playlist_order WHERE set_id=?1 AND ordinal>?2 AND ?3 IS NOT NULL ORDER BY ordinal LIMIT 128"
        }
        (OrderStore::Playlist, true) => {
            "SELECT track_id,ordinal,random_key FROM playlist_order INDEXED BY playlist_random_order WHERE set_id=?1 AND (random_key,ordinal)>(?3,?2) ORDER BY random_key,ordinal LIMIT 128"
        }
        (OrderStore::Group, false) => {
            "SELECT track_id,ordinal,random_key FROM bulk_group_order WHERE set_id=?1 AND ordinal>?2 AND ?3 IS NOT NULL ORDER BY ordinal LIMIT 128"
        }
        (OrderStore::Group, true) => {
            "SELECT track_id,ordinal,random_key FROM bulk_group_order INDEXED BY bulk_group_random_order WHERE set_id=?1 AND (random_key,ordinal)>(?3,?2) ORDER BY random_key,ordinal LIMIT 128"
        }
    };
    // Retain one bounded track buffer and only the final cursor key. Copying
    // every row's key into a separate Vec adds no ordering authority.
    let mut tracks = Vec::new();
    let mut last = None;
    let mut last_key = [0u8; 16];
    let mut key_len = 0;
    {
        let mut s = tx.prepare_cached(sql)?;
        let mut rows = s.query(params![id, cursor.after, cursor.key])?;
        while let Some(row) = rows.next()? {
            tracks.push(TrackId::new(row.get(0)?)?);
            last = Some(row.get(1)?);
            let key = row.get_ref(2)?.as_blob().map_err(|_| LibraryError::InvalidSchema)?;
            if !matches!(key.len(), 0 | 16) {
                return Err(LibraryError::InvalidSchema);
            }
            key_len = key.len();
            last_key[..key_len].copy_from_slice(key);
        }
    }
    super::collections::stage_chunk(tx, draft, &tracks)?;
    let next = last.map_or_else(
        || cursor.clone(),
        |after| OrderCursor {
            after,
            key: last_key[..key_len].to_vec(),
        },
    );
    Ok((next, tracks.len()))
}

impl Database {
    pub(crate) fn group_order_cursor() -> OrderCursor {
        OrderCursor {
            after: -1,
            key: Vec::new(),
        }
    }
}
