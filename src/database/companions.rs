//! Read-only, bounded admission for SQLite 3.50.2 companion files.
//!
//! This intentionally accepts less than SQLite's forgiving recovery routines.
//! SQLite can ignore an invalid frame/header/checksum and recover an earlier
//! prefix. Admission instead preserves the whole input on any ambiguous tail.
//! WAL reset tails with old salts, torn writes, no-sync journal record counts,
//! super-journals and erased PERSIST headers are unsupported. In particular,
//! an old-salt WAL tail can be legitimate after a native reset interrupted
//! before commit; rejecting it is a visible compatibility limit, not proof of
//! corruption. The new runtime uses DELETE journals to avoid producing it.
//! One native incomplete-transaction shape is supported: walFrames may overwrite
//! an uncommitted page and defer rewriting its checksum chain until commit.
//! walEncodeFrame then emits zero salt/checksum fields for appended frames. A
//! checksum-valid committed prefix may therefore be followed by complete,
//! zero-commit frames with current salts or zero salt/checksum fields. Admission
//! requires at least one such zero-field marker; a later commit, foreign salts,
//! torn suffix or ordinary checksum failure without that marker fails closed.
//! No committed frame is admitted without its valid chain. This is recognition
//! of native format, not proof against adversarially modified commit markers;
//! the caller must still validate recovered schema/integrity on its private copy.
//!
//! Journal chunks require exact finite synced record counts, matching original
//! size/page/sector fields, complete records and native checksums. One final
//! unsynced chunk is accepted only with zero magic/count and retained native
//! nonce/page/sector fields; its complete records are checked although
//! hot rollback ignores them. An all-zero nonempty file is not evidence of a
//! safely retired journal. Padding must match the native zero/repeated-header
//! layout; stale reused padding and partial unsynced writes fail closed.
//!
//! Source contract: pinned sqlite3.c writeJournalHdr/readJournalHdr,
//! pager_cksum/pager_playback, walChecksumBytes/walDecodeFrame/walIndexRecover.
//! Checksums provide SQLite-format consistency, not cryptographic authenticity.
//! The supplied byte cap admits physical companion bytes; logical images also
//! remain within the enclosing database's version-specific ceiling (768 MiB for
//! current schemas, 256 MiB for legacy admission) and the supplied page cap.
use crate::worker::LibraryError;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

const MAX_PAGE_BYTES: usize = 65_536;
const WAL_MAGIC: u32 = 0x377f_0682;
const WAL_VERSION: u32 = 3_007_000;
const JOURNAL_MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];

#[cfg(test)]
pub(super) fn validate_wal(
    path: &Path,
    max_pages: u32,
    max_bytes: u64,
) -> Result<(), LibraryError> {
    validate_wal_cancellable(
        path,
        max_pages,
        max_bytes,
        &super::StartupControl::new(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            false,
        ))),
    )
}
pub(super) fn validate_wal_cancellable(
    path: &Path,
    max_pages: u32,
    max_bytes: u64,
    startup: &super::StartupControl,
) -> Result<(), LibraryError> {
    startup.check()?;
    let (mut file, length) = open_bounded(path, max_bytes)?;
    if length == 0 {
        return Ok(());
    }
    if length < 32 {
        return Err(LibraryError::RecoveryRequired);
    }
    let mut header = [0u8; 32];
    read_exact(&mut file, &mut header)?;
    let magic = be32(&header[..4]);
    let page_size = be32(&header[8..12]);
    if magic & !1 != WAL_MAGIC || be32(&header[4..8]) != WAL_VERSION || !valid_page_size(page_size)
    {
        return Err(LibraryError::RecoveryRequired);
    }
    let big_endian = magic & 1 != 0;
    let mut checksum = wal_checksum(&header[..24], big_endian, [0; 2]);
    if checksum != [be32(&header[24..28]), be32(&header[28..32])] {
        return Err(LibraryError::RecoveryRequired);
    }
    let frame_bytes = u64::from(page_size) + 24;
    if !(length - 32).is_multiple_of(frame_bytes) {
        return Err(LibraryError::RecoveryRequired);
    }
    let mut page = [0u8; MAX_PAGE_BYTES];
    let mut frame = [0u8; 24];
    let mut committed_prefix = false;
    let mut rechecksum_tail = false;
    let mut zero_marker = false;
    for _ in 0..(length - 32) / frame_bytes {
        startup.check()?;
        read_exact(&mut file, &mut frame)?;
        read_exact(&mut file, &mut page[..page_size as usize])?;
        let page_number = be32(&frame[..4]);
        let commit_pages = be32(&frame[4..8]);
        if page_number == 0 {
            return Err(LibraryError::RecoveryRequired);
        }
        admit_pages(page_number, page_size, max_pages, max_bytes)?;
        if commit_pages != 0 {
            admit_pages(commit_pages, page_size, max_pages, max_bytes)?;
            if page_number > commit_pages {
                return Err(LibraryError::RecoveryRequired);
            }
        }
        let current_salts = frame[8..16] == header[16..24];
        let deferred_fields = frame[8..24] == [0; 16];
        if !rechecksum_tail {
            checksum = wal_checksum(&frame[..8], big_endian, checksum);
            checksum = wal_checksum(&page[..page_size as usize], big_endian, checksum);
            if current_salts && checksum == [be32(&frame[16..20]), be32(&frame[20..24])] {
                committed_prefix |= commit_pages != 0;
                continue;
            }
            if !committed_prefix {
                return Err(LibraryError::RecoveryRequired);
            }
            rechecksum_tail = true;
        }
        // A native in-place overwrite invalidates the earlier uncommitted
        // checksum; subsequent appended frames identify deferred rechecksum by
        // zeroing both salts and both checksums. Inspect every remaining frame
        // so SQLite cannot silently discard a later committed transaction.
        if commit_pages != 0 || (!current_salts && !deferred_fields) {
            return Err(LibraryError::RecoveryRequired);
        }
        zero_marker |= deferred_fields;
    }
    if rechecksum_tail && !zero_marker {
        return Err(LibraryError::RecoveryRequired);
    }
    unchanged_length(&file, length)
}

#[cfg(test)]
pub(super) fn validate_journal(
    path: &Path,
    max_pages: u32,
    max_bytes: u64,
) -> Result<(), LibraryError> {
    validate_journal_cancellable(
        path,
        max_pages,
        max_bytes,
        &super::StartupControl::new(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            false,
        ))),
    )
}
pub(super) fn validate_journal_cancellable(
    path: &Path,
    max_pages: u32,
    max_bytes: u64,
    startup: &super::StartupControl,
) -> Result<(), LibraryError> {
    startup.check()?;
    let (mut file, length) = open_bounded(path, max_bytes)?;
    if length == 0 {
        return Ok(());
    }
    if length < 28 {
        return Err(LibraryError::RecoveryRequired);
    }
    // SQLite probes this footer for a super-journal before playback. Never let
    // it interpret an admitted companion as permission to access another path.
    let mut footer = [0u8; 8];
    file.seek(SeekFrom::Start(length - 8))?;
    read_exact(&mut file, &mut footer)?;
    if footer == JOURNAL_MAGIC {
        return Err(LibraryError::RecoveryRequired);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut page = [0u8; MAX_PAGE_BYTES];
    let mut offset = 0u64;
    let mut original_shape = None;
    let mut total_records = 0u64;
    while offset < length {
        startup.check()?;
        if length - offset < 28 {
            return Err(LibraryError::RecoveryRequired);
        }
        let mut header = [0u8; 28];
        read_exact(&mut file, &mut header)?;
        let count = be32(&header[8..12]);
        let nonce = be32(&header[12..16]);
        let original_pages = be32(&header[16..20]);
        let sector_size = be32(&header[20..24]);
        let page_size = be32(&header[24..28]);
        let cold = header[..12] == [0; 12];
        if (!cold && header[..8] != JOURNAL_MAGIC)
            || count == u32::MAX
            || !valid_page_size(page_size)
            || !(32..=65_536).contains(&sector_size)
            || !sector_size.is_power_of_two()
        {
            return Err(LibraryError::RecoveryRequired);
        }
        let shape = (original_pages, sector_size, page_size);
        if original_shape.is_some_and(|first| first != shape) {
            return Err(LibraryError::RecoveryRequired);
        }
        original_shape = Some(shape);
        admit_pages(original_pages, page_size, max_pages, max_bytes)?;
        if length - offset < u64::from(sector_size) {
            return Err(LibraryError::RecoveryRequired);
        }
        validate_header_padding(&mut file, &header, sector_size, page_size, &mut page)?;
        offset += u64::from(sector_size);
        let record_bytes = u64::from(page_size) + 8;
        let records = if cold {
            // A native unsynced header is terminal. No stale or partial data is
            // ignored simply because SQLite would not play this chunk back.
            if !(length - offset).is_multiple_of(record_bytes) {
                return Err(LibraryError::RecoveryRequired);
            }
            (length - offset) / record_bytes
        } else {
            u64::from(count)
        };
        total_records = total_records
            .checked_add(records)
            .ok_or(LibraryError::ValidationLimit)?;
        // Bounds work even if a malformed file repeats records for one page.
        if total_records > max_bytes / record_bytes {
            return Err(LibraryError::ValidationLimit);
        }
        if records > (length - offset) / record_bytes {
            return Err(LibraryError::RecoveryRequired);
        }
        for _ in 0..records {
            startup.check()?;
            let mut number = [0u8; 4];
            let mut stored = [0u8; 4];
            read_exact(&mut file, &mut number)?;
            read_exact(&mut file, &mut page[..page_size as usize])?;
            read_exact(&mut file, &mut stored)?;
            let number = be32(&number);
            if number == 0
                || number == 0x4000_0000 / page_size + 1
                || number > original_pages
                || journal_checksum(&page[..page_size as usize], nonce) != be32(&stored)
            {
                return Err(LibraryError::RecoveryRequired);
            }
            offset += record_bytes;
        }
        if offset == length {
            break;
        }
        // New headers start on sector boundaries. Accept only fully present,
        // zero alignment gaps, never a partial trailing gap or stale contents.
        let next = offset.div_ceil(u64::from(sector_size)) * u64::from(sector_size);
        if next >= length {
            return Err(LibraryError::RecoveryRequired);
        }
        read_exact(&mut file, &mut page[..(next - offset) as usize])?;
        if page[..(next - offset) as usize].iter().any(|&b| b != 0) {
            return Err(LibraryError::RecoveryRequired);
        }
        offset = next;
    }
    unchanged_length(&file, length)
}

fn validate_header_padding(
    file: &mut File,
    header: &[u8; 28],
    sector_size: u32,
    page_size: u32,
    buffer: &mut [u8; MAX_PAGE_BYTES],
) -> Result<(), LibraryError> {
    let size = (sector_size - 28) as usize;
    read_exact(file, &mut buffer[..size])?;
    // writeJournalHdr repeats its page-sized buffer if sector > page. The
    // repeated copies retain initial zero magic/count even after syncJournal
    // overwrites the first copy's magic/count. The other header fields match.
    for (index, &byte) in buffer[..size].iter().enumerate() {
        let position = (index + 28) % page_size as usize;
        let expected = if position < 12 {
            0
        } else if position < 28 {
            header[position]
        } else {
            0
        };
        if byte != expected {
            return Err(LibraryError::RecoveryRequired);
        }
    }
    Ok(())
}

fn open_bounded(path: &Path, max_bytes: u64) -> Result<(File, u64), LibraryError> {
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    if length > max_bytes {
        return Err(LibraryError::ValidationLimit);
    }
    Ok((file, length))
}
fn unchanged_length(file: &File, length: u64) -> Result<(), LibraryError> {
    if file.metadata()?.len() != length {
        return Err(LibraryError::RecoveryRequired);
    }
    Ok(())
}
fn read_exact(file: &mut File, bytes: &mut [u8]) -> Result<(), LibraryError> {
    file.read_exact(bytes).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            LibraryError::RecoveryRequired
        } else {
            LibraryError::Io(error)
        }
    })
}
fn valid_page_size(size: u32) -> bool {
    (512..=65_536).contains(&size) && size.is_power_of_two()
}
fn admit_pages(
    pages: u32,
    page_size: u32,
    max_pages: u32,
    max_bytes: u64,
) -> Result<(), LibraryError> {
    let logical_cap = super::MAX_STARTUP_DATABASE_BYTES.min(max_bytes);
    if pages > max_pages || u64::from(pages) * u64::from(page_size) > logical_cap {
        return Err(LibraryError::ValidationLimit);
    }
    Ok(())
}
fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().expect("fixed-size format field"))
}
fn wal_checksum(bytes: &[u8], big_endian: bool, mut state: [u32; 2]) -> [u32; 2] {
    for pair in bytes.as_chunks::<8>().0 {
        let word = |part: &[u8]| {
            let part = part.try_into().expect("four-byte checksum word");
            if big_endian {
                u32::from_be_bytes(part)
            } else {
                u32::from_le_bytes(part)
            }
        };
        state[0] = state[0]
            .wrapping_add(word(&pair[..4]))
            .wrapping_add(state[1]);
        state[1] = state[1]
            .wrapping_add(word(&pair[4..]))
            .wrapping_add(state[0]);
    }
    state
}
fn journal_checksum(page: &[u8], mut state: u32) -> u32 {
    let mut index = page.len() - 200;
    while index > 0 {
        state = state.wrapping_add(u32::from(page[index]));
        if index < 200 {
            break;
        }
        index -= 200;
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Sandbox;
    use std::fs;

    const TEST_CAP: u64 = 1024 * 1024;

    fn fixture_wal(big_endian: bool) -> Vec<u8> {
        // Independent literal expectations for a 512-byte zero page, page=1,
        // commit size=1 and these salts. Both checksum word orders are covered.
        let (header_checksum, frame_checksum) = if big_endian {
            (
                [674_832_719u32, 1_606_273_271],
                [1_347_432_326u32, 2_371_215_937],
            )
        } else {
            (
                [1_294_022_437u32, 4_106_795_610],
                [1_130_009_440u32, 479_108_173],
            )
        };
        let mut bytes = Vec::new();
        for value in [
            WAL_MAGIC | u32::from(big_endian),
            WAL_VERSION,
            512,
            0,
            0x1234_5678,
            0x90ab_cdef,
            header_checksum[0],
            header_checksum[1],
            1,
            1,
            0x1234_5678,
            0x90ab_cdef,
            frame_checksum[0],
            frame_checksum[1],
        ] {
            bytes.extend(value.to_be_bytes());
        }
        bytes.resize(568, 0);
        bytes
    }
    fn check_wal(bytes: &[u8], pages: u32, cap: u64) -> Result<(), LibraryError> {
        let sandbox = Sandbox::new("wal-parser");
        let path = sandbox.paths.database_path().with_file_name("fixture-wal");
        fs::write(&path, bytes).unwrap();
        let result = validate_wal(&path, pages, cap);
        assert_eq!(fs::read(path).unwrap(), bytes);
        result
    }
    fn journal_header(count: u32, cold: bool, sector: u32, nonce: u32) -> Vec<u8> {
        let mut header = Vec::new();
        header.extend(if cold { [0; 8] } else { JOURNAL_MAGIC });
        for value in [count, nonce, 2, sector, 512] {
            header.extend(value.to_be_bytes());
        }
        header.resize(sector as usize, 0);
        if sector > 512 {
            let mut repeated = header[..28].to_vec();
            repeated[..12].fill(0);
            for index in (512..sector as usize).step_by(512) {
                header[index..index + 28].copy_from_slice(&repeated);
            }
        }
        header
    }
    fn journal_record(page_number: u32, nonce: u32) -> Vec<u8> {
        let mut record = Vec::new();
        record.extend(page_number.to_be_bytes());
        let mut page = [0u8; 512];
        page[112] = 7;
        page[312] = 5;
        record.extend(page);
        // The native 512-byte journal checksum samples only offsets312/112.
        record.extend(nonce.wrapping_add(12).to_be_bytes());
        record
    }
    fn fixture_journal(cold: bool) -> Vec<u8> {
        let mut bytes = journal_header(u32::from(!cold), cold, 512, 0x1234_5678);
        bytes.extend(journal_record(1, 0x1234_5678));
        bytes
    }
    fn check_journal(bytes: &[u8], pages: u32, cap: u64) -> Result<(), LibraryError> {
        let sandbox = Sandbox::new("journal-parser");
        let path = sandbox
            .paths
            .database_path()
            .with_file_name("fixture-journal");
        fs::write(&path, bytes).unwrap();
        let result = validate_journal(&path, pages, cap);
        assert_eq!(fs::read(path).unwrap(), bytes);
        result
    }

    #[test]
    fn wal_accepts_both_checksum_orders_and_empty_files() {
        check_wal(&[], 2, TEST_CAP).unwrap();
        for order in [false, true] {
            let bytes = fixture_wal(order);
            check_wal(&bytes, 2, TEST_CAP).unwrap();
            check_wal(&bytes[..32], 2, TEST_CAP).unwrap();
        }
    }

    #[test]
    fn wal_rejects_corrupt_headers_frames_and_torn_or_stale_tails() {
        let valid = fixture_wal(false);
        for index in [0, 4, 8, 24, 40, 48, 56, 567] {
            let mut bytes = valid.clone();
            bytes[index] ^= 1;
            assert!(matches!(
                check_wal(&bytes, 256, TEST_CAP),
                Err(LibraryError::RecoveryRequired)
            ));
        }
        for length in [1, 31, 33, 56, 567] {
            assert!(matches!(
                check_wal(&valid[..length], 256, TEST_CAP),
                Err(LibraryError::RecoveryRequired)
            ));
        }
        let mut bytes = valid.clone();
        bytes.extend(&valid[32..]);
        // Even same-salt duplicate frames are rejected: their checksum must
        // extend the preceding frame, not restart at the original header.
        assert!(matches!(
            check_wal(&bytes, 256, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
        bytes[568 + 8] ^= 1;
        assert!(matches!(
            check_wal(&bytes, 256, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
    }

    #[test]
    fn wal_distinguishes_limits_from_recovery_errors() {
        let bytes = fixture_wal(false);
        assert!(matches!(
            check_wal(&bytes, 0, TEST_CAP),
            Err(LibraryError::ValidationLimit)
        ));
        assert!(matches!(
            check_wal(&bytes, 2, 567),
            Err(LibraryError::ValidationLimit)
        ));
        // Physical file is within568bytes; an advertised two-page commit is
        // beyond that logical byte cap, independently of checksum acceptance.
        let mut bytes = bytes;
        bytes[36..40].copy_from_slice(&2u32.to_be_bytes());
        assert!(matches!(
            check_wal(&bytes, 2, 568),
            Err(LibraryError::ValidationLimit)
        ));
    }

    #[test]
    fn wal_recognizes_only_complete_native_uncommitted_rechecksum_suffix() {
        let prefix = fixture_wal(false);
        let mut overwritten = prefix[32..].to_vec();
        overwritten[4..8].fill(0); // No commit; original checksum is now stale.
        overwritten[24] = 7; // Native in-place page overwrite.
        let mut marker = overwritten.clone();
        marker[8..24].fill(0); // walEncodeFrame when iReCksum != 0.
        let mut valid = prefix.clone();
        valid.extend(&overwritten);
        valid.extend(&marker);
        check_wal(&valid, 2, TEST_CAP).unwrap();
        let mut direct_marker = prefix.clone();
        direct_marker.extend(&marker);
        check_wal(&direct_marker, 2, TEST_CAP).unwrap();

        let mut missing_marker = prefix.clone();
        missing_marker.extend(&overwritten);
        assert!(matches!(
            check_wal(&missing_marker, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));

        let mut later_commit = valid.clone();
        later_commit.extend(&prefix[32..]);
        assert!(matches!(
            check_wal(&later_commit, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
        let mut marker_commit = valid.clone();
        marker_commit[32 + 2 * 536 + 4..32 + 2 * 536 + 8].copy_from_slice(&1u32.to_be_bytes());
        assert!(matches!(
            check_wal(&marker_commit, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));

        let mut foreign_salt = valid.clone();
        foreign_salt[568 + 8] ^= 1;
        assert!(matches!(
            check_wal(&foreign_salt, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
        let mut damaged_commit = valid.clone();
        damaged_commit[56] ^= 1;
        assert!(matches!(
            check_wal(&damaged_commit, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
        valid.pop();
        assert!(matches!(
            check_wal(&valid, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
    }

    #[test]
    fn journal_accepts_native_synced_cold_and_repeated_sector_headers() {
        check_journal(&[], 2, TEST_CAP).unwrap();
        for cold in [false, true] {
            check_journal(&fixture_journal(cold), 2, TEST_CAP).unwrap();
            check_journal(&journal_header(0, cold, 512, 7), 2, TEST_CAP).unwrap();
        }
        // SQLite's random initializer may legitimately be zero. Valid retained
        // shape and record checksums still distinguish an erased PERSIST header.
        let mut zero_nonce = journal_header(0, true, 512, 0);
        zero_nonce.extend(journal_record(1, 0));
        check_journal(&zero_nonce, 2, TEST_CAP).unwrap();
        check_journal(&journal_header(0, true, 512, 0), 2, TEST_CAP).unwrap();
        let mut bytes = journal_header(1, false, 1024, 19);
        bytes.extend(journal_record(2, 19));
        check_journal(&bytes, 2, TEST_CAP).unwrap();
    }

    #[test]
    fn journal_accepts_synced_chunks_and_final_complete_unsynced_chunk() {
        for final_cold in [false, true] {
            let mut bytes = fixture_journal(false);
            bytes.resize(1536, 0);
            bytes.extend(journal_header(u32::from(!final_cold), final_cold, 512, 29));
            bytes.extend(journal_record(2, 29));
            check_journal(&bytes, 2, TEST_CAP).unwrap();
        }
    }

    #[test]
    fn journal_rejects_corrupt_records_headers_padding_and_unsupported_shapes() {
        let valid = fixture_journal(false);
        for index in [0, 11, 15, 23, 27, 28, 515, 628, 828, 1031] {
            let mut bytes = valid.clone();
            bytes[index] ^= 1;
            assert!(matches!(
                check_journal(&bytes, 256, TEST_CAP),
                Err(LibraryError::RecoveryRequired)
            ));
        }
        for length in [1, 27, 511, 513, 1031] {
            assert!(matches!(
                check_journal(&valid[..length], 256, TEST_CAP),
                Err(LibraryError::RecoveryRequired)
            ));
        }
        let mut bytes = valid.clone();
        bytes[8..12].fill(0xff);
        assert!(matches!(
            check_journal(&bytes, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
        bytes = valid.clone();
        bytes[..28].fill(0);
        assert!(matches!(
            check_journal(&bytes, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
        bytes = fixture_journal(true);
        bytes[12..16].fill(0);
        assert!(matches!(
            check_journal(&bytes, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
        bytes = valid.clone();
        bytes.extend(JOURNAL_MAGIC);
        assert!(matches!(
            check_journal(&bytes, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
        bytes = valid;
        bytes.push(0);
        assert!(matches!(
            check_journal(&bytes, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
    }

    #[test]
    fn journal_rejects_cross_chunk_shapes_and_reserved_page_numbers() {
        let mut bytes = fixture_journal(false);
        bytes.resize(1536, 0);
        let mut header = journal_header(1, false, 512, 29);
        header[16..20].copy_from_slice(&1u32.to_be_bytes());
        bytes.extend(header);
        bytes.extend(journal_record(1, 29));
        assert!(matches!(
            check_journal(&bytes, 2, TEST_CAP),
            Err(LibraryError::RecoveryRequired)
        ));
        for number in [0, 3, 0x4000_0000 / 512 + 1] {
            let mut bytes = journal_header(1, false, 512, 7);
            bytes.extend(journal_record(number, 7));
            assert!(matches!(
                check_journal(&bytes, 2, TEST_CAP),
                Err(LibraryError::RecoveryRequired)
            ));
        }
    }

    #[test]
    fn journal_distinguishes_physical_and_original_image_limits() {
        let bytes = fixture_journal(false);
        assert!(matches!(
            check_journal(&bytes, 1, TEST_CAP),
            Err(LibraryError::ValidationLimit)
        ));
        assert!(matches!(
            check_journal(&bytes, 2, 1031),
            Err(LibraryError::ValidationLimit)
        ));
        let bytes = journal_header(0, true, 512, 7);
        assert!(matches!(
            check_journal(&bytes, 2, 512),
            Err(LibraryError::ValidationLimit)
        ));
    }

    #[test]
    fn physical_companion_capacity_does_not_enlarge_logical_database_cap() {
        let mut wal = fixture_wal(false);
        let oversized_pages = (super::super::MAX_STARTUP_DATABASE_BYTES / 65_536 + 1) as u32;
        wal[8..12].copy_from_slice(&65_536u32.to_be_bytes());
        let checksum = wal_checksum(&wal[..24], false, [0; 2]);
        wal[24..28].copy_from_slice(&checksum[0].to_be_bytes());
        wal[28..32].copy_from_slice(&checksum[1].to_be_bytes());
        wal[36..40].copy_from_slice(&oversized_pages.to_be_bytes());
        wal.resize(32 + 24 + 65_536, 0);
        assert!(matches!(
            check_wal(&wal, 65_536, super::super::MAX_WAL_BYTES),
            Err(LibraryError::ValidationLimit)
        ));
        let mut journal = journal_header(0, true, 512, 7);
        journal[16..20].copy_from_slice(&oversized_pages.to_be_bytes());
        journal[24..28].copy_from_slice(&65_536u32.to_be_bytes());
        assert!(matches!(
            check_journal(&journal, 65_536, super::super::MAX_WAL_BYTES),
            Err(LibraryError::ValidationLimit)
        ));
    }
}
