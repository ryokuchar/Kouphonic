//! Bounded serial payload owners. Construction and accounting stay together.
use super::*;
use crate::database::metadata::TextAttempt;

/// Immutable after capture, so the admitted charge cannot diverge from payload.
pub(super) struct ImportEntry {
    row: ImportRow,
    attempt: TextAttempt,
    owned: usize,
}
impl ImportEntry {
    pub(super) fn new(row: ImportRow, attempt: TextAttempt) -> Self {
        let owned = row.owned_bytes() + attempt.owned_bytes();
        Self {
            row,
            attempt,
            owned,
        }
    }
}

/// The only production insertion pairs one row with one selected-text attempt.
/// Retain the existing separate allocations and conservative inline charges.
pub(super) struct ImportBatch {
    rows: Vec<ImportRow>,
    text: Vec<TextAttempt>,
    bytes: usize,
}

impl ImportBatch {
    /// Transfer the original payload without reserving a successor while the
    /// synchronous SQL call is in flight. Refill follows that call's outcome.
    fn handoff(&mut self) -> Self {
        std::mem::replace(
            self,
            Self {
                rows: Vec::new(),
                text: Vec::new(),
                bytes: 0,
            },
        )
    }

    pub(super) fn new() -> Result<Self, LibraryError> {
        let rows = Vec::with_capacity(MAX_IMPORT_ROWS);
        let bytes = Self::outer_bytes(rows.capacity())?;
        Ok(Self {
            rows,
            text: Vec::new(),
            bytes,
        })
    }

    pub(super) fn outer_bytes(capacity: usize) -> Result<usize, LibraryError> {
        capacity
            .checked_mul(std::mem::size_of::<ImportRow>())
            .ok_or(LibraryError::InvalidImport)
    }

    pub(super) fn contains(&self, key: &[u8]) -> bool {
        self.rows.iter().any(|row| row.path_key == key)
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(super) fn parts(&self) -> (&[ImportRow], &[TextAttempt]) {
        (&self.rows, &self.text)
    }

    pub(super) fn needs_flush(&self, owned: usize) -> Result<bool, LibraryError> {
        if self.rows.len() == MAX_IMPORT_ROWS {
            return Ok(true);
        }
        Ok(self
            .bytes
            .checked_add(owned)
            .ok_or(LibraryError::InvalidImport)?
            > MAX_IMPORT_BATCH_BYTES)
    }

    /// Reserve text before the admission check, as in the original accumulator.
    pub(super) fn needs_flush_text(&mut self, entry: &ImportEntry) -> Result<bool, LibraryError> {
        self.prepare_text();
        self.needs_flush(entry.owned)
    }

    fn prepare_text(&mut self) {
        if self.text.capacity() == 0 {
            self.text = Vec::with_capacity(MAX_IMPORT_ROWS);
            self.bytes += self.text.capacity() * std::mem::size_of::<TextAttempt>();
        }
    }

    pub(super) fn push_text(&mut self, entry: ImportEntry) -> Result<(), LibraryError> {
        self.prepare_text();
        let bytes = self
            .bytes
            .checked_add(entry.owned)
            .ok_or(LibraryError::InvalidImport)?;
        if self.rows.len() != self.text.len()
            || self.rows.len() >= MAX_IMPORT_ROWS
            || self.rows.len() == self.rows.capacity()
            || self.text.len() == self.text.capacity()
            || bytes > MAX_IMPORT_BATCH_BYTES
        {
            return Err(LibraryError::InvalidImport);
        }
        // Both capacities are admitted before either move; neither push allocates.
        self.rows.push(entry.row);
        self.text.push(entry.attempt);
        self.bytes = bytes;
        Ok(())
    }

    // Legacy row-only controls exercise the original database admission boundary.
    // They cannot construct a production selected-text command with unpaired rows.
    #[cfg(test)]
    pub(super) fn push(&mut self, row: ImportRow, owned: usize) -> Result<(), LibraryError> {
        let bytes = self
            .bytes
            .checked_add(owned)
            .ok_or(LibraryError::InvalidImport)?;
        if !self.text.is_empty()
            || owned != row.owned_bytes()
            || self.rows.len() >= MAX_IMPORT_ROWS
            || self.rows.len() == self.rows.capacity()
            || bytes > MAX_IMPORT_BATCH_BYTES
        {
            return Err(LibraryError::InvalidImport);
        }
        self.rows.push(row);
        self.bytes = bytes;
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn take(&mut self) -> Result<Vec<ImportRow>, LibraryError> {
        Ok(std::mem::replace(self, Self::new()?).rows)
    }
    #[cfg(test)]
    pub(super) fn rows_for_test(&self) -> &Vec<ImportRow> {
        &self.rows
    }
    #[cfg(test)]
    pub(super) fn set_rows_for_test(&mut self, rows: Vec<ImportRow>) {
        self.rows = rows;
    }
    #[cfg(test)]
    pub(super) fn set_bytes_for_test(&mut self, bytes: usize) {
        self.bytes = bytes;
    }
}

pub(super) const MAX_SEEN_KEY_BYTES: usize = 64 * 1024;

/// Each registered spelling travels with its object key. Verified unchanged
/// sources stay pinned separately until their synchronous reply is consumed.
pub(super) struct SeenBatch {
    paths: Vec<(Vec<u8>, Vec<u8>)>,
    guards: Vec<std::fs::File>,
    bytes: usize,
    #[cfg(test)]
    keys: Vec<Vec<u8>>,
}

impl SeenBatch {
    /// Guards travel with the drained owner until its original reply retires.
    fn handoff(&mut self) -> Self {
        std::mem::replace(
            self,
            Self {
                paths: Vec::new(),
                guards: Vec::new(),
                bytes: 0,
                #[cfg(test)]
                keys: Vec::new(),
            },
        )
    }

    pub(super) fn new() -> Self {
        Self {
            paths: Vec::with_capacity(MAX_IMPORT_ROWS),
            guards: Vec::new(),
            bytes: 0,
            #[cfg(test)]
            keys: Vec::with_capacity(MAX_IMPORT_ROWS),
        }
    }
    fn len(&self) -> usize {
        #[cfg(test)]
        if !self.keys.is_empty() {
            return self.keys.len();
        }
        self.paths.len()
    }
    pub(super) fn needs_flush(&self, capacity: usize) -> Result<bool, LibraryError> {
        if self.len() == MAX_IMPORT_ROWS {
            return Ok(true);
        }
        Ok(self
            .bytes
            .checked_add(capacity)
            .ok_or(LibraryError::InvalidImport)?
            > MAX_SEEN_KEY_BYTES)
    }
    pub(super) fn push_path(
        &mut self,
        key: Vec<u8>,
        path: Vec<u8>,
        guard: Option<std::fs::File>,
    ) -> Result<(), LibraryError> {
        let owned = key
            .capacity()
            .checked_add(path.capacity())
            .ok_or(LibraryError::InvalidImport)?;
        #[cfg(test)]
        if !self.keys.is_empty() {
            return Err(LibraryError::InvalidImport);
        }
        if self.needs_flush(owned)? || self.paths.len() == self.paths.capacity() {
            return Err(LibraryError::InvalidImport);
        }
        // Changed-source presence touches carry no guard. Allocate the bounded
        // pin bank only when an unchanged source actually transfers its pin.
        if guard.is_some() {
            if self.guards.capacity() == 0 {
                self.guards = Vec::with_capacity(MAX_IMPORT_ROWS);
            }
            if self.guards.len() == self.guards.capacity() {
                return Err(LibraryError::InvalidImport);
            }
        }
        self.bytes += owned;
        self.paths.push((key, path));
        if let Some(guard) = guard {
            self.guards.push(guard);
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn push(&mut self, key: Vec<u8>) -> Result<(), LibraryError> {
        let bytes = self
            .bytes
            .checked_add(key.capacity())
            .ok_or(LibraryError::InvalidImport)?;
        if !self.paths.is_empty()
            || self.keys.len() >= MAX_IMPORT_ROWS
            || self.keys.len() == self.keys.capacity()
            || bytes > MAX_SEEN_KEY_BYTES
        {
            return Err(LibraryError::InvalidImport);
        }
        self.keys.push(key);
        self.bytes = bytes;
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn take(&mut self) -> Vec<Vec<u8>> {
        std::mem::replace(self, Self::new()).keys
    }
    #[cfg(test)]
    pub(super) fn keys_for_test(&self) -> &Vec<Vec<u8>> {
        &self.keys
    }
    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
    #[cfg(test)]
    pub(super) fn set_keys_for_test(&mut self, keys: Vec<Vec<u8>>) {
        self.keys = keys;
    }
    #[cfg(test)]
    pub(super) fn set_bytes_for_test(&mut self, bytes: usize) {
        self.bytes = bytes;
    }
}

pub(super) fn flush_seen(
    seen: &mut SeenBatch,
    scan: Option<RootScan>,
    client: &Client,
) -> Result<(), LibraryError> {
    flush_seen_inner(seen, scan, client, true)
}

fn flush_seen_inner(
    seen: &mut SeenBatch,
    scan: Option<RootScan>,
    client: &Client,
    refill: bool,
) -> Result<(), LibraryError> {
    if seen.len() != 0 {
        let batch = seen.handoff();
        #[cfg(test)]
        if !batch.keys.is_empty() {
            let result = client.seen(batch.keys, scan);
            drop(batch.guards);
            if refill {
                *seen = SeenBatch::new();
            }
            return result.map(|_| ());
        }
        let result = client.seen_paths(batch.paths, scan);
        drop(batch.guards);
        if refill {
            *seen = SeenBatch::new();
        }
        result?;
    }
    Ok(())
}

pub(super) fn flush(
    rows: &mut ImportBatch,
    scan: Option<RootScan>,
    client: &Client,
    progress: &mut ImportProgress,
) -> Result<(), LibraryError> {
    flush_inner(rows, scan, client, progress, true)
}

/// Enumeration has ended. Keep the same serial SQL acknowledgments and source
/// pins, but consume the accumulators without allocating unused successors.
pub(super) fn flush_final(
    mut rows: ImportBatch,
    mut seen: SeenBatch,
    scan: Option<RootScan>,
    client: &Client,
    progress: &mut ImportProgress,
) -> Result<(), LibraryError> {
    flush_inner(&mut rows, scan, client, progress, false)?;
    flush_seen_inner(&mut seen, scan, client, false)
}

fn flush_inner(
    rows: &mut ImportBatch,
    scan: Option<RootScan>,
    client: &Client,
    progress: &mut ImportProgress,
    refill: bool,
) -> Result<(), LibraryError> {
    if rows.len() == 0 {
        return Ok(());
    }
    let batch = rows.handoff();
    #[cfg(test)]
    let committed = if batch.text.is_empty() {
        client.batch(batch.rows, scan)
    } else {
        client.text_batch(batch, scan)
    };
    #[cfg(not(test))]
    let committed = client.text_batch(batch, scan);
    // Normal replies follow SQL payload release; terminal worker stop can
    // abandon the call earlier under the existing original-owner cleanup.
    // Restore on success and error while retaining the RPC error's precedence.
    if refill {
        match ImportBatch::new() {
            Ok(refill) => *rows = refill,
            Err(error) => {
                committed?;
                return Err(error);
            }
        }
    }
    let committed = committed?;
    progress.committed += committed as u64;
    client.control.publish(*progress);
    Ok(())
}

#[cfg(test)]
#[path = "../../dev/tests/astra_library_attempt_20261023.rs"]
mod invariant_tests;

#[cfg(test)]
#[path = "../../dev/tests/metadata_job_backpressure.rs"]
mod backpressure_tests;
