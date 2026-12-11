// Symphonia
// Copyright (c) 2019-2026 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Borrowed codebook preflight and requested construction layouts. A quote is
//! not a decoder permit, full setup validation, or whole-process memory bound.

use std::{fmt, mem};

pub const MAX_SETUP_BYTES: u64 = 65536;
pub const MAX_VQ_BYTES: u64 = 1048576;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuoteErrorKind {
    InvalidHeader,
    InvalidExtent,
    InvalidOrderedRun,
    InvalidTree,
    InvalidLookup,
    UnsupportedZeroDimensionVq,
    ArithmeticLimit,
    SetupByteLimit,
    VqByteLimit,
    RequestedByteLimit,
    WorkLimit,
    AllocationFailure,
    ConstructionMismatch,
    Canceled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuoteError {
    pub kind: QuoteErrorKind,
    pub at_bit: u64,
    pub required: u64,
    pub allowed: Option<u64>,
}
impl fmt::Display for QuoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Vorbis {:?} at bit {}: required={}, allowed={:?}",
            self.kind, self.at_bit, self.required, self.allowed
        )
    }
}
impl std::error::Error for QuoteError {}
type Result<T> = std::result::Result<T, QuoteError>;

#[derive(Debug)]
pub enum ConstructionError {
    Quote(QuoteError),
    Backend(symphonia_core::errors::Error),
}
impl ConstructionError {
    pub(crate) fn canceled() -> Self {
        Self::Quote(error(QuoteErrorKind::Canceled, 0))
    }
}
impl From<QuoteError> for ConstructionError {
    fn from(value: QuoteError) -> Self {
        Self::Quote(value)
    }
}
impl From<symphonia_core::errors::Error> for ConstructionError {
    fn from(value: symphonia_core::errors::Error) -> Self {
        Self::Backend(value)
    }
}
impl From<std::io::Error> for ConstructionError {
    fn from(value: std::io::Error) -> Self {
        Self::Backend(symphonia_core::errors::Error::IoError(value))
    }
}
impl fmt::Display for ConstructionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Quote(e) => e.fmt(f),
            Self::Backend(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for ConstructionError {}

fn error(kind: QuoteErrorKind, at_bit: u64) -> QuoteError {
    QuoteError {
        kind,
        at_bit,
        required: 0,
        allowed: None,
    }
}
fn add(a: u64, b: u64, at: u64) -> Result<u64> {
    a.checked_add(b)
        .ok_or_else(|| error(QuoteErrorKind::ArithmeticLimit, at))
}
fn mul(a: u64, b: u64, at: u64) -> Result<u64> {
    a.checked_mul(b)
        .ok_or_else(|| error(QuoteErrorKind::ArithmeticLimit, at))
}

/// Source parser operations and loop visits, not encoded bytes renamed as CPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParseWork {
    pub field_reads: u64,
    pub bit_steps: u64,
    pub entry_visits: u64,
    pub ordered_runs: u64,
    pub tree_depth_visits: u64,
    pub root_multiply_checks: u64,
}
impl ParseWork {
    pub fn total_visits(self) -> Result<u64> {
        [
            self.field_reads,
            self.bit_steps,
            self.entry_visits,
            self.ordered_runs,
            self.tree_depth_visits,
            self.root_multiply_checks,
        ]
        .into_iter()
        .try_fold(0, |sum, n| add(sum, n, 0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookQuote {
    pub start_bit: u64,
    pub end_bit: u64,
    pub dimensions: u16,
    pub entries: u32,
    pub used_codewords: u32,
    pub codeword_slots: u32,
    pub lookup_type: u8,
    pub bits_per_block: u8,
    pub maximum_code_length: u8,
    pub multiplicands: u64,
    pub vq_cells: u64,
    pub vlc_blocks: u64,
    pub vlc_logical_entries: u64,
    pub legacy_vlc_capacity_entries: u64,
    pub direct_vlc_capacity_entries: u64,
    pub code_lens_bytes: u64,
    pub code_values_bytes: u64,
    pub code_words_bytes: u64,
    pub multiplicand_bytes: u64,
    pub vq_bytes: u64,
    pub direct_vlc_bytes: u64,
    pub retained_backing_bytes: u64,
    pub construction_peak_backing_bytes: u64,
    pub parse_work_visits: u64,
    pub construction_work_upper: u64,
}

/// Codebook backing/control quote only. Complete codec and surrounding original
/// owners must be joined before this may become construction permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetupQuote {
    books: u16,
    encoded_setup_bytes: u64,
    end_of_books_bit: u64,
    retained_backing_bytes: u64,
    peak_backing_bytes: u64,
    codebook_owner_bytes: u64,
    vq_bytes: u64,
    direct_vlc_bytes: u64,
    parse_work: ParseWork,
    construction_work_upper: u64,
}
impl SetupQuote {
    pub fn books(self) -> u16 {
        self.books
    }
    pub fn encoded_setup_bytes(self) -> u64 {
        self.encoded_setup_bytes
    }
    pub fn end_of_books_bit(self) -> u64 {
        self.end_of_books_bit
    }
    pub fn retained_backing_bytes(self) -> u64 {
        self.retained_backing_bytes
    }
    pub fn peak_backing_bytes(self) -> u64 {
        self.peak_backing_bytes
    }
    pub fn codebook_owner_bytes(self) -> u64 {
        self.codebook_owner_bytes
    }
    pub fn vq_bytes(self) -> u64 {
        self.vq_bytes
    }
    pub fn direct_vlc_bytes(self) -> u64 {
        self.direct_vlc_bytes
    }
    pub fn parse_work(self) -> ParseWork {
        self.parse_work
    }
    pub fn construction_work_upper(self) -> u64 {
        self.construction_work_upper
    }
    pub fn complete_codec_constructor(self) -> bool {
        false
    }
    pub fn require_backing_budget(self, allowed_bytes: u64) -> Result<()> {
        if self.peak_backing_bytes > allowed_bytes {
            return Err(QuoteError {
                kind: QuoteErrorKind::RequestedByteLimit,
                at_bit: self.end_of_books_bit,
                required: self.peak_backing_bytes,
                allowed: Some(allowed_bytes),
            });
        }
        Ok(())
    }
}

struct Bits<'a> {
    data: &'a [u8],
    at: u64,
    work: ParseWork,
}
impl Bits<'_> {
    fn get(&mut self, width: u32) -> Result<u32> {
        if width > 32 {
            return Err(error(QuoteErrorKind::InvalidExtent, self.at));
        }
        let end = add(self.at, u64::from(width), self.at)?;
        if end > self.data.len() as u64 * 8 {
            return Err(error(QuoteErrorKind::InvalidExtent, self.at));
        }
        crate::full_resource::source_work(u64::from(width) + 1)?;
        self.work.field_reads = add(self.work.field_reads, 1, self.at)?;
        self.work.bit_steps = add(self.work.bit_steps, u64::from(width), self.at)?;
        let mut value = 0;
        for bit in 0..width {
            let at = self.at + u64::from(bit);
            value |= u32::from((self.data[(at / 8) as usize] >> (at & 7)) & 1) << bit;
        }
        self.at = end;
        Ok(value)
    }
    fn skip(&mut self, width: u64) -> Result<()> {
        let end = add(self.at, width, self.at)?;
        if end > self.data.len() as u64 * 8 {
            return Err(error(QuoteErrorKind::InvalidExtent, self.at));
        }
        // This is one checked extent/position operation, not width CPU visits.
        self.work.field_reads = add(self.work.field_reads, 1, self.at)?;
        self.at = end;
        Ok(())
    }
}

/// Holds only a borrowed original setup and scalar cursor/work. Each returned
/// book plan is ephemeral; no input-sized plan/tree/vector/history is retained.
pub struct SetupBooks<'a> {
    bits: Bits<'a>,
    count: u16,
    remaining: u16,
}
impl<'a> SetupBooks<'a> {
    pub fn new(setup: &'a [u8]) -> Result<Self> {
        if setup.len() as u64 > MAX_SETUP_BYTES {
            return Err(QuoteError {
                kind: QuoteErrorKind::SetupByteLimit,
                at_bit: 0,
                required: setup.len() as u64,
                allowed: Some(MAX_SETUP_BYTES),
            });
        }
        if setup.get(..7) != Some(&b"\x05vorbis"[..]) {
            return Err(error(QuoteErrorKind::InvalidHeader, 0));
        }
        let mut bits = Bits {
            data: setup,
            at: 56,
            work: ParseWork::default(),
        };
        let count = bits.get(8)? as u16 + 1;
        Ok(Self {
            bits,
            count,
            remaining: count,
        })
    }
    pub fn count(&self) -> u16 {
        self.count
    }
    pub fn work(&self) -> ParseWork {
        self.bits.work
    }
    pub fn position_bits(&self) -> u64 {
        self.bits.at
    }

    pub fn next_book(&mut self, mut canceled: impl FnMut() -> bool) -> Result<Option<BookQuote>> {
        if self.remaining == 0 {
            return Ok(None);
        }
        if canceled() {
            return Err(error(QuoteErrorKind::Canceled, self.bits.at));
        }
        let b = &mut self.bits;
        let work_start = b.work.total_visits()?;
        let start_bit = b.at;
        if b.get(24)? != 0x564342 {
            return Err(error(QuoteErrorKind::InvalidHeader, start_bit));
        }
        let dimensions = b.get(16)? as u16;
        let entries = b.get(24)?;
        let mut histogram = [0u32; 33];
        let mut used = 0u32;
        if b.get(1)? != 0 {
            let mut length = b.get(5)? + 1;
            let mut assigned = 0;
            while assigned < entries {
                if canceled() {
                    return Err(error(QuoteErrorKind::Canceled, b.at));
                }
                b.work.ordered_runs = add(b.work.ordered_runs, 1, b.at)?;
                if length > 32 {
                    return Err(error(QuoteErrorKind::InvalidOrderedRun, b.at));
                }
                let n = b.get(32 - (entries - assigned).leading_zeros())?;
                if n > entries - assigned {
                    return Err(error(QuoteErrorKind::InvalidOrderedRun, b.at));
                }
                histogram[length as usize] += n;
                assigned += n;
                used += n;
                length += 1;
            }
        } else {
            let sparse = b.get(1)? != 0;
            for entry in 0..entries {
                if entry & 255 == 0 && canceled() {
                    return Err(error(QuoteErrorKind::Canceled, b.at));
                }
                b.work.entry_visits = add(b.work.entry_visits, 1, b.at)?;
                if !sparse || b.get(1)? != 0 {
                    let length = b.get(5)? + 1;
                    histogram[length as usize] += 1;
                    used += 1;
                }
            }
        }
        let maximum = histogram.iter().rposition(|n| *n != 0).unwrap_or(0) as u8;
        let width = maximum.clamp(4, 8);
        let duplicate = used == 1 && histogram[1] == 1;
        let slots = used + u32::from(duplicate);
        if duplicate {
            histogram[1] = 2;
        }
        let mut internal = u64::from(slots != 0);
        let mut blocks = internal;
        for (length, leaves) in histogram.iter().enumerate().skip(1) {
            b.work.tree_depth_visits = add(b.work.tree_depth_visits, 1, b.at)?;
            internal = mul(internal, 2, b.at)?
                .checked_sub(u64::from(*leaves))
                .ok_or_else(|| error(QuoteErrorKind::InvalidTree, b.at))?;
            if length % usize::from(width) == 0 && internal != 0 {
                blocks = add(blocks, internal, b.at)?;
            }
        }
        if internal != 0 {
            return Err(error(QuoteErrorKind::InvalidTree, b.at));
        }
        let lookup = b.get(4)? as u8;
        if lookup > 2 {
            return Err(error(QuoteErrorKind::InvalidLookup, b.at));
        }
        let cells = if lookup == 0 {
            0
        } else {
            mul(u64::from(entries), u64::from(dimensions), b.at)?
        };
        let mut multiplicands = 0;
        if lookup != 0 {
            b.skip(64)?;
            let value_bits = b.get(4)? + 1;
            b.skip(1)?;
            multiplicands = if lookup == 2 {
                cells
            } else {
                root(entries, dimensions, &mut b.work, b.at)?
            };
            b.skip(mul(multiplicands, u64::from(value_bits), b.at)?)?;
            if dimensions == 0 {
                return Err(error(QuoteErrorKind::UnsupportedZeroDimensionVq, b.at));
            }
        }
        let logical = mul(blocks, 1u64 << width, b.at)?;
        let legacy_capacity = if logical == 0 {
            0
        } else {
            logical
                .checked_next_power_of_two()
                .ok_or_else(|| error(QuoteErrorKind::ArithmeticLimit, b.at))?
        };
        let lens = u64::from(slots);
        let values = mul(lens, 4, b.at)?;
        let words = values;
        let mul_bytes = mul(multiplicands, 2, b.at)?;
        let vq_bytes = mul(cells, 4, b.at)?;
        let entry_bytes = symphonia_core::io::vlc::Codebook::<symphonia_core::io::vlc::Entry32x32>::table_entry_layout().size() as u64;
        let vlc_bytes = mul(logical, entry_bytes, b.at)?;
        let retained = add(vq_bytes, vlc_bytes, b.at)?;
        let common = add(lens, values, b.at)?;
        let vq_peak = add(add(vq_bytes, mul_bytes, b.at)?, common, b.at)?;
        let vlc_peak = add(add(retained, common, b.at)?, words, b.at)?;
        let parse_visits = b
            .work
            .total_visits()?
            .checked_sub(work_start)
            .ok_or_else(|| error(QuoteErrorKind::ConstructionMismatch, b.at))?;
        // One descriptor replay plus actual length/multiplicand reads, marker
        // synthesis <=64 visits/codeword, zero/expand VQ cells and direct LUT.
        let construction_work = [
            mul(parse_visits, 2, b.at)?,
            mul(multiplicands, 18, b.at)?,
            mul(lens, 74, b.at)?,
            mul(cells, 2, b.at)?,
            mul(logical, 2, b.at)?,
            128,
        ]
        .into_iter()
        .try_fold(0, |sum, n| add(sum, n, b.at))?;
        self.remaining -= 1;
        Ok(Some(BookQuote {
            start_bit,
            end_bit: b.at,
            dimensions,
            entries,
            used_codewords: used,
            codeword_slots: slots,
            lookup_type: lookup,
            bits_per_block: width,
            maximum_code_length: maximum,
            multiplicands,
            vq_cells: cells,
            vlc_blocks: blocks,
            vlc_logical_entries: logical,
            legacy_vlc_capacity_entries: legacy_capacity,
            direct_vlc_capacity_entries: logical,
            code_lens_bytes: lens,
            code_values_bytes: values,
            code_words_bytes: words,
            multiplicand_bytes: mul_bytes,
            vq_bytes,
            direct_vlc_bytes: vlc_bytes,
            retained_backing_bytes: retained,
            construction_peak_backing_bytes: vq_peak.max(vlc_peak),
            parse_work_visits: parse_visits,
            construction_work_upper: construction_work,
        }))
    }

    pub fn quote(setup: &'a [u8], mut canceled: impl FnMut() -> bool) -> Result<SetupQuote> {
        let mut cursor = Self::new(setup)?;
        let owners = mul(
            u64::from(cursor.count),
            mem::size_of::<crate::codebook::VorbisCodebook>() as u64,
            0,
        )?;
        let mut retained = owners;
        let mut peak = owners;
        let mut vq = 0;
        let mut vlc = 0;
        let mut construction_work = 0;
        while let Some(book) = cursor.next_book(&mut canceled)? {
            peak = peak.max(add(
                retained,
                book.construction_peak_backing_bytes,
                book.start_bit,
            )?);
            retained = add(retained, book.retained_backing_bytes, book.start_bit)?;
            vq = add(vq, book.vq_bytes, book.start_bit)?;
            vlc = add(vlc, book.direct_vlc_bytes, book.start_bit)?;
            construction_work = add(
                construction_work,
                book.construction_work_upper,
                book.start_bit,
            )?;
        }
        // Extents/grammar for all books precede the valid-resource refusal.
        if vq > MAX_VQ_BYTES {
            return Err(QuoteError {
                kind: QuoteErrorKind::VqByteLimit,
                at_bit: cursor.bits.at,
                required: vq,
                allowed: Some(MAX_VQ_BYTES),
            });
        }
        Ok(SetupQuote {
            books: cursor.count,
            encoded_setup_bytes: setup.len() as u64,
            end_of_books_bit: cursor.bits.at,
            retained_backing_bytes: retained,
            peak_backing_bytes: peak,
            codebook_owner_bytes: owners,
            vq_bytes: vq,
            direct_vlc_bytes: vlc,
            parse_work: cursor.bits.work,
            construction_work_upper: add(construction_work, 16, 0)?,
        })
    }
}

fn root(entries: u32, dimensions: u16, work: &mut ParseWork, at: u64) -> Result<u64> {
    if entries == 0 || dimensions == 0 {
        return Ok(0);
    }
    fn leq(
        base: u64,
        mut exponent: u16,
        limit: u64,
        work: &mut ParseWork,
        at: u64,
    ) -> Result<bool> {
        let mut product = 1u64;
        let mut factor = base;
        while exponent != 0 {
            if exponent & 1 != 0 {
                work.root_multiply_checks = add(work.root_multiply_checks, 1, at)?;
                let Some(value) = product.checked_mul(factor) else {
                    return Ok(false);
                };
                if value > limit {
                    return Ok(false);
                }
                product = value;
            }
            exponent >>= 1;
            if exponent != 0 {
                work.root_multiply_checks = add(work.root_multiply_checks, 1, at)?;
                let Some(value) = factor.checked_mul(factor) else {
                    return Ok(false);
                };
                if value > limit {
                    return Ok(false);
                }
                factor = value;
            }
        }
        Ok(product <= limit)
    }
    let (mut low, mut high) = (0, u64::from(entries) + 1);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if leq(middle, dimensions, u64::from(entries), work, at)? {
            low = middle;
        } else {
            high = middle;
        }
    }
    Ok(low)
}

/// An optional stricter budget for this precise codebook-construction scope.
/// Dynamic mode preserves the physical setup and actual cumulative VQ fences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookBudget {
    DynamicExistingFences,
    RequestedBytes(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookConstructionReceipt {
    pub retained_backing_bytes: u64,
    pub peak_requested_backing_bytes: u64,
    pub constructor_work_visits: u64,
    pub allowed_constructor_work_visits: u64,
    pub allocation_requests: u64,
}

/// Actual original book owners. No public field or scalar quote constructs this
/// object. The caller still owns carrier/source and whole-codec admission.
pub struct CodebookSet {
    books: Vec<crate::codebook::VorbisCodebook>,
    quote: SetupQuote,
    receipt: BookConstructionReceipt,
}
impl CodebookSet {
    pub(crate) fn into_parts(
        self,
    ) -> (
        Vec<crate::codebook::VorbisCodebook>,
        BookConstructionReceipt,
    ) {
        (self.books, self.receipt)
    }
    pub fn quote(&self) -> SetupQuote {
        self.quote
    }
    pub fn receipt(&self) -> BookConstructionReceipt {
        self.receipt
    }
    pub fn dimensions(&self, index: usize) -> Option<u16> {
        self.books.get(index).map(|book| book.dimensions())
    }
    pub fn read_scalar<B: symphonia_core::io::ReadBitsRtl>(
        &self,
        index: usize,
        bits: &mut B,
    ) -> symphonia_core::errors::Result<u32> {
        self.books
            .get(index)
            .ok_or(symphonia_core::errors::Error::DecodeError(
                "vorbis: book index",
            ))?
            .read_scalar(bits)
    }
}

struct Ledger<'a> {
    live: u64,
    peak: u64,
    allowed: u64,
    work: u64,
    work_allowed: u64,
    requests: u64,
    poll_at: u64,
    canceled: &'a mut dyn FnMut() -> bool,
}
impl Ledger<'_> {
    fn visit(&mut self, count: u64) -> Result<()> {
        crate::full_resource::source_work(count)?;
        let next = add(self.work, count, 0)?;
        if next > self.work_allowed {
            return Err(QuoteError {
                kind: QuoteErrorKind::WorkLimit,
                at_bit: 0,
                required: next,
                allowed: Some(self.work_allowed),
            });
        }
        if next >= self.poll_at {
            if (self.canceled)() {
                return Err(error(QuoteErrorKind::Canceled, 0));
            }
            self.poll_at = next.saturating_add(256);
        }
        self.work = next;
        Ok(())
    }
    fn reserve(&mut self, bytes: u64) -> Result<()> {
        if (self.canceled)() {
            return Err(error(QuoteErrorKind::Canceled, 0));
        }
        let next = add(self.live, bytes, 0)?;
        if next > self.allowed {
            return Err(QuoteError {
                kind: QuoteErrorKind::RequestedByteLimit,
                at_bit: 0,
                required: next,
                allowed: Some(self.allowed),
            });
        }
        self.live = next;
        self.peak = self.peak.max(next);
        self.requests += u64::from(bytes != 0);
        Ok(())
    }
    fn release(&mut self, bytes: u64) -> Result<()> {
        crate::full_resource::source_release(bytes)?;
        self.live = self
            .live
            .checked_sub(bytes)
            .ok_or_else(|| error(QuoteErrorKind::ConstructionMismatch, 0))?;
        Ok(())
    }
}

fn reserved_vec<T>(capacity: u64, ledger: &mut Ledger<'_>) -> Result<Vec<T>> {
    let count = usize::try_from(capacity).map_err(|_| error(QuoteErrorKind::ArithmeticLimit, 0))?;
    let layout = std::alloc::Layout::array::<T>(count)
        .map_err(|_| error(QuoteErrorKind::ArithmeticLimit, 0))?;
    ledger.reserve(layout.size() as u64)?;
    crate::full_resource::source_request(layout)?;
    let mut data = Vec::new();
    if data.try_reserve_exact(count).is_err() {
        ledger.release(layout.size() as u64)?;
        return Err(QuoteError {
            kind: QuoteErrorKind::AllocationFailure,
            at_bit: 0,
            required: layout.size() as u64,
            allowed: None,
        });
    }
    if data.capacity() != count {
        drop(data);
        ledger.release(layout.size() as u64)?;
        return Err(error(QuoteErrorKind::ConstructionMismatch, 0));
    }
    Ok(data)
}
fn push<T>(data: &mut Vec<T>, value: T, ledger: &mut Ledger<'_>) -> Result<()> {
    ledger.visit(1)?;
    if data.len() == data.capacity() {
        return Err(error(QuoteErrorKind::ConstructionMismatch, 0));
    }
    data.push(value);
    Ok(())
}
fn get(bits: &mut Bits<'_>, width: u32, ledger: &mut Ledger<'_>) -> Result<u32> {
    ledger.visit(u64::from(width) + 1)?;
    bits.get(width)
}

struct TableObserver<'l, 'c> {
    ledger: &'l mut Ledger<'c>,
    expected_bytes: u64,
    requested: bool,
    failure: Option<QuoteError>,
}
impl symphonia_core::io::vlc::CodebookConstructionObserver for TableObserver<'_, '_> {
    fn reserve_table(&mut self, entries: usize, layout: std::alloc::Layout) -> std::io::Result<()> {
        let actual = layout.size() as u64;
        let result = if self.requested || actual != self.expected_bytes ||
            actual != entries as u64 * symphonia_core::io::vlc::Codebook::<symphonia_core::io::vlc::Entry32x32>::table_entry_layout().size() as u64 {
            Err(error(QuoteErrorKind::ConstructionMismatch, 0))
        } else { self.ledger.reserve(actual).and_then(|_|crate::full_resource::source_request(layout)) };
        if let Err(failure) = result {
            self.failure = Some(failure);
            return Err(std::io::ErrorKind::OutOfMemory.into());
        }
        self.requested = true;
        Ok(())
    }
    fn visit(&mut self, operations: u64) -> std::io::Result<()> {
        if let Err(failure) = self.ledger.visit(operations) {
            self.failure = Some(failure);
            return Err(std::io::ErrorKind::OutOfMemory.into());
        }
        Ok(())
    }
}

fn build_book(
    setup: &[u8],
    q: BookQuote,
    ledger: &mut Ledger<'_>,
) -> Result<crate::codebook::VorbisCodebook> {
    let before = ledger.live;
    let original_live = crate::full_resource::live();
    // Every temporary in the closure has actually dropped before this function
    // releases its charge on success/failure. Returned native backing survives.
    let result = (|| {
        let mut b = Bits {
            data: setup,
            at: q.start_bit,
            work: ParseWork::default(),
        };
        if get(&mut b, 24, ledger)? != 0x564342
            || get(&mut b, 16, ledger)? != u32::from(q.dimensions)
            || get(&mut b, 24, ledger)? != q.entries
        {
            return Err(error(QuoteErrorKind::ConstructionMismatch, b.at));
        }
        let mut lens = reserved_vec::<u8>(u64::from(q.codeword_slots), ledger)?;
        let mut values = reserved_vec::<u32>(u64::from(q.codeword_slots), ledger)?;
        if get(&mut b, 1, ledger)? != 0 {
            let mut length = get(&mut b, 5, ledger)? + 1;
            let mut assigned = 0;
            while assigned < q.entries {
                let count = get(&mut b, 32 - (q.entries - assigned).leading_zeros(), ledger)?;
                if length > 32 || count > q.entries - assigned {
                    return Err(error(QuoteErrorKind::InvalidOrderedRun, b.at));
                }
                for entry in assigned..assigned + count {
                    push(&mut lens, length as u8, ledger)?;
                    push(&mut values, entry, ledger)?;
                }
                assigned += count;
                length += 1;
            }
        } else {
            let sparse = get(&mut b, 1, ledger)? != 0;
            for entry in 0..q.entries {
                ledger.visit(1)?;
                if !sparse || get(&mut b, 1, ledger)? != 0 {
                    let length = get(&mut b, 5, ledger)? + 1;
                    push(&mut lens, length as u8, ledger)?;
                    push(&mut values, entry, ledger)?;
                }
            }
        }
        if lens.len() == 1 && lens[0] == 1 {
            let value = values[0];
            push(&mut lens, 1, ledger)?;
            push(&mut values, value, ledger)?;
        }
        if lens.len() != q.codeword_slots as usize
            || get(&mut b, 4, ledger)? != u32::from(q.lookup_type)
        {
            return Err(error(QuoteErrorKind::ConstructionMismatch, b.at));
        }
        let vq = if q.lookup_type != 0 {
            let minimum = crate::codebook::float32_unpack(get(&mut b, 32, ledger)?);
            let delta = crate::codebook::float32_unpack(get(&mut b, 32, ledger)?);
            let value_bits = get(&mut b, 4, ledger)? + 1;
            let sequence = get(&mut b, 1, ledger)? != 0;
            let mut multiplicands = reserved_vec::<u16>(q.multiplicands, ledger)?;
            for _ in 0..q.multiplicands {
                let value = get(&mut b, value_bits, ledger)? as u16;
                push(&mut multiplicands, value, ledger)?;
            }
            let mut vq = reserved_vec::<f32>(q.vq_cells, ledger)?;
            for _ in 0..q.vq_cells {
                push(&mut vq, 0.0, ledger)?;
            }
            for (entry, vector) in vq.chunks_exact_mut(usize::from(q.dimensions)).enumerate() {
                let mut last = 0.0;
                let mut divisor = 1u64;
                for (column, value) in vector.iter_mut().enumerate() {
                    ledger.visit(1)?;
                    let index = if q.lookup_type == 1 {
                        (entry as u64 / divisor) % q.multiplicands
                    } else {
                        entry as u64 * u64::from(q.dimensions) + column as u64
                    };
                    let scalar = *multiplicands
                        .get(index as usize)
                        .ok_or_else(|| error(QuoteErrorKind::ConstructionMismatch, b.at))?;
                    *value = f32::from(scalar) * delta + minimum + last;
                    if sequence {
                        last = *value;
                    }
                    if q.lookup_type == 1 {
                        divisor = mul(divisor, q.multiplicands, b.at)?;
                    }
                }
            }
            drop(multiplicands);
            ledger.release(q.multiplicand_bytes)?;
            Some(vq)
        } else {
            None
        };
        if b.at != q.end_bit {
            return Err(error(QuoteErrorKind::ConstructionMismatch, b.at));
        }
        let mut words = reserved_vec::<u32>(u64::from(q.codeword_slots), ledger)?;
        let mut next = [0u32; 33];
        for &length in &lens {
            let len = usize::from(length);
            let word = next[len];
            if length < 32 && word >> length != 0 {
                return Err(error(QuoteErrorKind::InvalidTree, b.at));
            }
            for i in (1..=len).rev() {
                ledger.visit(1)?;
                if next[i] & 1 != 0 {
                    if i == 1 {
                        next[1] = next[1]
                            .checked_add(1)
                            .ok_or_else(|| error(QuoteErrorKind::InvalidTree, b.at))?;
                    } else {
                        next[i] = next[i - 1] << 1;
                    }
                    break;
                }
                next[i] = next[i]
                    .checked_add(1)
                    .ok_or_else(|| error(QuoteErrorKind::InvalidTree, b.at))?;
            }
            let branch = next[len];
            for (shift, value) in next[len..].iter_mut().enumerate().skip(1) {
                ledger.visit(1)?;
                if *value == word << shift {
                    *value = branch << shift;
                } else {
                    break;
                }
            }
            push(&mut words, word, ledger)?;
        }
        if next
            .iter()
            .enumerate()
            .skip(1)
            .any(|(depth, n)| n & (u32::MAX >> (32 - depth)) != 0)
        {
            return Err(error(QuoteErrorKind::InvalidTree, b.at));
        }
        let mut builder = symphonia_core::io::vlc::CodebookBuilder::new(
            symphonia_core::io::vlc::BitOrder::Reverse,
        );
        builder.bits_per_read(q.bits_per_block);
        let mut observer = TableObserver {
            ledger,
            expected_bytes: q.direct_vlc_bytes,
            requested: false,
            failure: None,
        };
        let result = builder.make_fallible::<symphonia_core::io::vlc::Entry32x32>(
            &words,
            &lens,
            &values,
            &mut observer,
        );
        let codebook = match result {
            Ok(book) => book,
            Err(e) => {
                return Err(observer.failure.unwrap_or_else(|| {
                    error(
                        if e.kind() == std::io::ErrorKind::OutOfMemory {
                            QuoteErrorKind::AllocationFailure
                        } else {
                            QuoteErrorKind::ConstructionMismatch
                        },
                        b.at,
                    )
                }));
            }
        };
        Ok(crate::codebook::VorbisCodebook::from_constructed_parts(
            codebook,
            q.dimensions,
            vq,
        ))
    })();
    crate::full_resource::source_book_done(
        original_live
            + if result.is_ok() {
                q.retained_backing_bytes
            } else {
                0
            },
    )?;
    // No credit is issued while temporary or failed table storage is live.
    ledger.live = if result.is_ok() {
        add(before, q.retained_backing_bytes, q.end_bit)?
    } else {
        before
    };
    result
}

/// Construct only the authenticated borrowed setup's codebook owners. The
/// exact backing quote and stricter budget are checked before any allocation.
/// Full codec/carrier capability is never returned by this scoped constructor.
pub fn construct_books(
    setup: &[u8],
    budget: BookBudget,
    mut canceled: impl FnMut() -> bool,
) -> Result<CodebookSet> {
    let quote = SetupBooks::quote(setup, &mut canceled)?;
    if let BookBudget::RequestedBytes(allowed) = budget {
        quote.require_backing_budget(allowed)?;
    }
    let mut ledger = Ledger {
        live: 0,
        peak: 0,
        allowed: quote.peak_backing_bytes,
        work: 0,
        work_allowed: quote.construction_work_upper,
        requests: 0,
        poll_at: 0,
        canceled: &mut canceled,
    };
    let mut books =
        reserved_vec::<crate::codebook::VorbisCodebook>(u64::from(quote.books), &mut ledger)?;
    // The identical immutable descriptor pass is charged before its operations;
    // its own scalar counters/cancellation still advance between bounded chunks.
    ledger.visit(quote.parse_work.total_visits()?)?;
    let mut cursor = SetupBooks::new(setup)?;
    while let Some(q) = cursor.next_book(|| (ledger.canceled)())? {
        let book = build_book(setup, q, &mut ledger)?;
        push(&mut books, book, &mut ledger)?;
    }
    if ledger.live != quote.retained_backing_bytes || ledger.peak > quote.peak_backing_bytes {
        return Err(error(QuoteErrorKind::ConstructionMismatch, 0));
    }
    let receipt = BookConstructionReceipt {
        retained_backing_bytes: ledger.live,
        peak_requested_backing_bytes: ledger.peak,
        constructor_work_visits: ledger.work,
        allowed_constructor_work_visits: ledger.work_allowed,
        allocation_requests: ledger.requests,
    };
    Ok(CodebookSet {
        books,
        quote,
        receipt,
    })
}
