//! Versioned receipt encoding for readback on the same resolved installation.
//! These bytes never reconstruct a worker/action token or authorize replay.
use super::{CollectionError, MembershipDraft, MembershipGeneration};
use crate::storage::AppPaths;
fn root_bytes(paths: &AppPaths) -> impl Iterator<Item = u8> + '_ {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        paths
            .root()
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
    }
    #[cfg(not(windows))]
    {
        paths.root().as_os_str().as_encoded_bytes().iter().copied()
    }
}
impl MembershipDraft {
    /// Version1: KPMD, version byte1, platform byte (1 Windows UTF16LE;
    /// 2 non-Windows native bytes), generation u64LE, root length u32LE,
    /// then exact resolved installation-root bytes. Application owns storage.
    pub fn encode_recovery(self, paths: &AppPaths) -> Result<Vec<u8>, CollectionError> {
        let root_length = root_bytes(paths).count();
        if root_length == 0 || root_length > 32768 {
            return Err(CollectionError::InvalidIdentity);
        }
        let mut bytes = Vec::with_capacity(18 + root_length);
        bytes.extend_from_slice(b"KPMD\x01");
        bytes.push(if cfg!(windows) { 1 } else { 2 });
        bytes.extend_from_slice(&(self.0.get() as u64).to_le_bytes());
        bytes.extend_from_slice(&(root_length as u32).to_le_bytes());
        bytes.extend(root_bytes(paths));
        Ok(bytes)
    }
    /// Rejects malformed/version/platform/range/root mismatch. Success enables
    /// indexed RecoverOutcome only. NotRetained never authorizes replay.
    pub fn decode_recovery(bytes: &[u8], paths: &AppPaths) -> Result<Self, CollectionError> {
        if bytes.len() < 18
            || bytes.len() > 32786
            || &bytes[..5] != b"KPMD\x01"
            || bytes[5] != if cfg!(windows) { 1 } else { 2 }
        {
            return Err(CollectionError::InvalidIdentity);
        }
        let generation = u64::from_le_bytes(bytes[6..14].try_into().unwrap());
        let length = u32::from_le_bytes(bytes[14..18].try_into().unwrap()) as usize;
        if length == 0
            || length > 32768
            || bytes.len() != 18 + length
            || !bytes[18..].iter().copied().eq(root_bytes(paths))
        {
            return Err(CollectionError::InvalidIdentity);
        }
        let generation = i64::try_from(generation).map_err(|_| CollectionError::InvalidIdentity)?;
        Ok(Self(MembershipGeneration::new(generation)?))
    }
}
