// SPDX-License-Identifier: GPL-3.0-only
//! Pure RF64 ds64 size authority. Acquisition, source identity, physical extent,
//! PCM framing and the supported contiguous-data profile belong to the caller.
//! No allocation, source read, PCM access or retained per-chunk history occurs.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    TableExtent,
    TableBytes,
    ScratchBytes,
    MissingOccurrence { id: [u8; 4] },
    ArithmeticOverflow,
    HostSizeOverflow,
    LookupBudget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Invalid,
    Limit,
}

impl Error {
    pub const fn class(self) -> Class {
        match self {
            Self::ArithmeticOverflow | Self::HostSizeOverflow | Self::LookupBudget => Class::Limit,
            Self::TableExtent
            | Self::TableBytes
            | Self::ScratchBytes
            | Self::MissingOccurrence { .. } => Class::Invalid,
        }
    }
}

/// Counted table shape, independent of an unacquired opaque reservation tail.
/// This does not authenticate the physical ds64 extent or its position/order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableLayout {
    table_bytes: u64,
    scratch_bytes: u64,
    trailing_bytes: u64,
}

impl TableLayout {
    pub fn new(ds64_payload_bytes: u64, table_length: u32) -> Result<Self, Error> {
        let table_bytes = u64::from(table_length)
            .checked_mul(12)
            .ok_or(Error::ArithmeticOverflow)?;
        let required = 28u64
            .checked_add(table_bytes)
            .ok_or(Error::ArithmeticOverflow)?;
        let trailing_bytes = ds64_payload_bytes
            .checked_sub(required)
            .ok_or(Error::TableExtent)?;
        let scratch_bytes = u64::from(table_length)
            .checked_add(7)
            .ok_or(Error::ArithmeticOverflow)?
            / 8;
        Ok(Self {
            table_bytes,
            scratch_bytes,
            trailing_bytes,
        })
    }

    pub const fn table_bytes(self) -> u64 {
        self.table_bytes
    }
    pub const fn scratch_bytes(self) -> u64 {
        self.scratch_bytes
    }
    pub const fn trailing_bytes(self) -> u64 {
        self.trailing_bytes
    }

    /// Check host addressability before acquiring or reserving either buffer.
    pub fn host_lengths(self) -> Result<(usize, usize), Error> {
        Ok((
            usize::try_from(self.table_bytes).map_err(|_| Error::HostSizeOverflow)?,
            usize::try_from(self.scratch_bytes).map_err(|_| Error::HostSizeOverflow)?,
        ))
    }
}

/// RIFF sizes omit the eight-byte header and the pad byte for an odd body.
/// Caller supplies the payload offset and separately proves physical/root bounds.
pub fn checked_padded_end(payload_offset: u64, size: u64) -> Result<u64, Error> {
    payload_offset
        .checked_add(size)
        .and_then(|end| end.checked_add(size & 1))
        .ok_or(Error::ArithmeticOverflow)
}

/// One serial chunk walk's size authority. Caller admits exact table and scratch
/// capacities plus fixed control, before construction, and keeps cancellation
/// fences around acquisition/lookup. A lookup examines at most table_length
/// records; total visits cannot exceed lookup_budget. No work renews that budget.
///
/// Constructor touches only ceil(table_length/8) scratch bytes. Each lookup
/// scans from the beginning so equal IDs retain occurrence order. finish is O(1).
/// The table is immutable and the scratch exclusively borrowed for this lifetime.
#[derive(Debug)]
pub struct Resolver<'table, 'scratch> {
    table: &'table [u8],
    used: &'scratch mut [u8],
    data_size: u64,
    primary_data_used: bool,
    remaining: u32,
    lookup_steps: u64,
    lookup_budget: u64,
}

impl<'table, 'scratch> Resolver<'table, 'scratch> {
    pub fn new(
        data_size: u64,
        table_length: u32,
        table: &'table [u8],
        used: &'scratch mut [u8],
        lookup_budget: u64,
    ) -> Result<Self, Error> {
        // Layout is only a shape calculation here: caller separately proves the
        // acquired ds64 prefix/table and complete physical extent before entry.
        let layout = TableLayout::new(u64::MAX, table_length)?;
        let (table_bytes, scratch_bytes) = layout.host_lengths()?;
        if table.len() != table_bytes {
            return Err(Error::TableBytes);
        }
        if used.len() != scratch_bytes {
            return Err(Error::ScratchBytes);
        }
        used.fill(0);
        Ok(Self {
            table,
            used,
            data_size,
            primary_data_used: false,
            remaining: table_length,
            lookup_steps: 0,
            lookup_budget,
        })
    }

    /// Ordinary sizes remain authoritative and consume no table occurrence.
    /// The first sentinel data uses the fixed ds64 field; later sentinel data
    /// uses table authority. The caller enforces its contiguous-PCM policy.
    /// Only successful resolution changes occurrence state. Failed comparisons
    /// remain charged; resource failure must be propagated by the caller.
    pub fn resolve(&mut self, id: [u8; 4], raw_size: u32) -> Result<u64, Error> {
        if raw_size != u32::MAX {
            return Ok(u64::from(raw_size));
        }
        if id == *b"data" && !self.primary_data_used {
            self.primary_data_used = true;
            return Ok(self.data_size);
        }
        for (index, record) in self.table.as_chunks::<12>().0.iter().enumerate() {
            let next_steps = self
                .lookup_steps
                .checked_add(1)
                .ok_or(Error::LookupBudget)?;
            if next_steps > self.lookup_budget {
                return Err(Error::LookupBudget);
            }
            self.lookup_steps = next_steps;
            let mask = 1u8 << (index % 8);
            if self.used[index / 8] & mask == 0 && record[..4] == id {
                let mut size_bytes = [0; 8];
                size_bytes.copy_from_slice(&record[4..12]);
                let remaining = self
                    .remaining
                    .checked_sub(1)
                    .ok_or(Error::ArithmeticOverflow)?;
                self.used[index / 8] |= mask;
                self.remaining = remaining;
                return Ok(u64::from_le_bytes(size_bytes));
            }
        }
        Err(Error::MissingOccurrence { id })
    }

    /// Auxiliary unused records do not override any ordinary chunk size and
    /// alone establish no corruption. Report the count for caller diagnostics.
    pub const fn finish(&self) -> u32 {
        self.remaining
    }
    pub const fn lookup_steps(&self) -> u64 {
        self.lookup_steps
    }
}
