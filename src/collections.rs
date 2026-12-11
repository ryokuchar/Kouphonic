//! Bounded collection values. Identity, membership and consumed position are
//! independent of display names, library ordering and native transport state.
use crate::query::TrackId;
use std::{error::Error, fmt};
pub mod playlists;
mod recovery;
pub mod selection;
#[cfg(feature = "row-input-diagnostics")]
pub mod navigation_timing;

pub const MAX_USER_QUEUES: usize = 16;
pub const MAX_QUEUE_ROWS: usize = MAX_USER_QUEUES + 1;
pub const MAX_COLLECTION_PAGE: usize = 128;
pub const MAX_MEMBERSHIP_BATCH: usize = 128;
pub const MAX_GENERATION_PINS: usize = 32;
pub const MAX_RETIRED_GENERATIONS: usize = 8;
pub const MAX_NAME_SCALARS: usize = 128;
pub const MAX_NAME_BYTES: usize = 512;
pub const TEMPORARY_QUEUE_NAME: &str = "Temporary Queue";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionError {
    InvalidIdentity,
    InvalidName,
    InvalidCursor,
    InvalidPage,
    BatchTooLarge,
    MissingCollection,
    MissingTrack,
    Stale,
    QueueLimit,
    TemporaryImmutable,
    Exhausted,
    Busy,
}
impl fmt::Display for CollectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidIdentity => "Collection identity must be positive.",
            Self::InvalidName => "Collection name must be nonblank, contain no NUL and fit 128 characters / 512 UTF-8 bytes.",
            Self::InvalidCursor => "Queue checkpoint is invalid or its source observation changed.",
            Self::InvalidPage => "Collection page or ordinal is outside the admitted range.",
            Self::BatchTooLarge => "Collection membership batch exceeds 128 identities.",
            Self::MissingCollection => "The collection no longer exists.",
            Self::MissingTrack => "A collection track is no longer in the library.",
            Self::Stale => "Collection input changed; capture the operation again.",
            Self::QueueLimit => "At most 16 user queues can exist.",
            Self::TemporaryImmutable => "Temporary Queue cannot be renamed or appended to.",
            Self::Exhausted => "Collection sequence reached its supported limit.",
            Self::Busy => "Collection preparation or retained generations require bounded cleanup or owner retirement.",
        })
    }
}
impl Error for CollectionError {}

macro_rules! identity {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(i64);
        impl $name {
            pub fn new(value: i64) -> Result<Self, CollectionError> {
                if value <= 0 {
                    return Err(CollectionError::InvalidIdentity);
                }
                Ok(Self(value))
            }
            pub fn get(self) -> i64 {
                self.0
            }
        }
    };
}
identity!(QueueId);
identity!(PlaylistId);
identity!(MembershipGeneration);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CollectionId {
    Queue(QueueId),
    Playlist(PlaylistId),
}
impl CollectionId {
    pub fn get(self) -> i64 {
        match self {
            Self::Queue(id) => id.get(),
            Self::Playlist(id) => id.get(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionName(String);
impl CollectionName {
    pub fn new(value: &str) -> Result<Self, CollectionError> {
        let value = value.trim();
        if value.is_empty()
            || value.len() > MAX_NAME_BYTES
            || value.chars().take(MAX_NAME_SCALARS + 1).count() > MAX_NAME_SCALARS
            || value.contains('\0')
        {
            return Err(CollectionError::InvalidName);
        }
        Ok(Self(value.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectionStamp {
    pub id: CollectionId,
    pub generation: MembershipGeneration,
    pub revision: u64,
    pub library_revision: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionSummary {
    pub stamp: CollectionStamp,
    pub name: CollectionName,
    pub temporary: bool,
    /// None requires an incremental count at this stamp; never a physical count.
    pub count: Option<u64>,
    pub last_play_sequence: u64,
    pub has_cursor: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionCatalogPage {
    pub revision: u64,
    pub rows: Vec<CollectionSummary>,
    pub next_after: Option<PlaylistId>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectionMember {
    pub track: TrackId,
    pub ordinal: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MembershipPage {
    pub stamp: CollectionStamp,
    pub rows: Vec<CollectionMember>,
    pub next_after: Option<u64>,
    pub inspected: usize,
}

/// Persisted observation, never a fresh decoder/source credential. The caller
/// must re-admit the source and processing configuration before playback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueCursor {
    pub track: TrackId,
    pub consumed_frames: u64,
    pub sample_rate: u32,
    pub channels: u16,
    pub total_frames: Option<u64>,
    pub object_key: Vec<u8>,
    pub file_bytes: u64,
    pub modified_ns: i64,
    pub stream_fingerprint: Vec<u8>,
}
impl QueueCursor {
    pub fn validate(&self) -> Result<(), CollectionError> {
        if self.consumed_frames > i64::MAX as u64
            || self.file_bytes > i64::MAX as u64
            || !(1..=768_000).contains(&self.sample_rate)
            || !(1..=32).contains(&self.channels)
            || self
                .total_frames
                .is_some_and(|v| v > i64::MAX as u64 || self.consumed_frames > v)
            || self.object_key.is_empty()
            || self.object_key.len() > 32_768
            || self.stream_fingerprint.is_empty()
            || self.stream_fingerprint.len() > 2048
        {
            return Err(CollectionError::InvalidCursor);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectionState {
    pub catalog_revision: u64,
    pub session_revision: u64,
    pub selected_queue: Option<QueueId>,
}

/// A full replacement is prepared out of view. Existing destinations use a CAS
/// stamp; new objects become visible only in the final metadata transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnapshotDestination {
    Replace(CollectionStamp),
    CreateQueue(CollectionName),
    CreatePlaylist(CollectionName),
    ReplaceTemporary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectionCleanup {
    pub removed_members: usize,
    pub removed_generation: bool,
}

/// Opaque scalar receipt for the sole SQL owner's staged membership operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MembershipDraft(pub(crate) MembershipGeneration);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GenerationPin(pub(crate) u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotOutcome {
    Preparing,
    Sealed,
    Published(CollectionId),
    Retired(Option<CollectionId>),
    /// The receipt was reclaimed. This is not proof of non-commit or replay permission.
    NotRetained,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MembershipScan {
    pub(crate) stamp: CollectionStamp,
    pub(crate) after: Option<u64>,
    pub(crate) stop_before: Option<u64>,
    pub(crate) count: u64,
    pub(crate) complete: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanProgress {
    pub count: u64,
    pub complete: bool,
    pub inspected: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NeighborStep {
    pub member: Option<CollectionMember>,
    pub next_after: Option<u64>,
    pub inspected: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaleCleanup {
    pub next_after: Option<(TrackId, MembershipGeneration)>,
    pub inspected: usize,
    pub removed: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TombstoneCleanup {
    pub next_after: Option<TrackId>,
    pub inspected: usize,
    pub removed: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_preserve_unicode_and_validate_before_allocation() {
        assert_eq!(
            CollectionName::new(" \t音楽 😀\n").unwrap().as_str(),
            "音楽 😀"
        );
        for invalid in [" ", "\0", &"x".repeat(129), &"😀".repeat(129)] {
            assert_eq!(
                CollectionName::new(invalid),
                Err(CollectionError::InvalidName)
            );
        }
        assert_eq!(
            CollectionName::new(&"😀".repeat(128))
                .unwrap()
                .as_str()
                .len(),
            512
        );
        assert!(QueueId::new(0).is_err());
        assert!(PlaylistId::new(-1).is_err());
    }

    #[test]
    fn cursor_keeps_exact_late_frames_without_decoder_ceiling() {
        let mut cursor = QueueCursor {
            track: TrackId::new(1).unwrap(),
            consumed_frames: 48_000 * 60 * 120,
            sample_rate: 48_000,
            channels: 2,
            total_frames: None,
            object_key: vec![1],
            file_bytes: 100,
            modified_ns: 0,
            stream_fingerprint: vec![1],
        };
        cursor.validate().unwrap();
        assert_eq!(cursor.consumed_frames, 345_600_000);
        cursor.consumed_frames = i64::MAX as u64;
        cursor.validate().unwrap();
        cursor.consumed_frames += 1;
        assert_eq!(cursor.validate(), Err(CollectionError::InvalidCursor));
        cursor.consumed_frames = 11;
        cursor.total_frames = Some(10);
        assert_eq!(cursor.validate(), Err(CollectionError::InvalidCursor));
    }
}
