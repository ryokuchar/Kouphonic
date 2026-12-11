//! Scalar playlist operation contracts, independent of worker lifetime tokens.
use super::CollectionError;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaylistOrder {
    Stored,
    Shuffle { seed: u64 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeleteReceipt(i64);
impl DeleteReceipt {
    pub fn new(id: i64) -> Result<Self, CollectionError> {
        if id > 0 {
            Ok(Self(id))
        } else {
            Err(CollectionError::InvalidIdentity)
        }
    }
    pub fn get(self) -> i64 {
        self.0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeleteOutcome {
    pub receipt: DeleteReceipt,
    pub total: u64,
    pub deleted: u64,
    pub skipped: u64,
    pub complete: bool,
    pub cancelled: bool,
}
