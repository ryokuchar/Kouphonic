//! GPL-3.0-only. Setup/worker copies reserve their full request before copying.
//! These helpers grant no source/output ownership or whole-process memory cap.
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Capacity,
    InvalidUtf16,
}

pub(crate) fn bytes<T: Copy>(input: &[T]) -> Result<Vec<T>, Error> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(input.len())
        .map_err(|_| Error::Capacity)?;
    result.extend_from_slice(input);
    Ok(result)
}

pub(crate) fn path(input: &Path) -> Result<PathBuf, Error> {
    let mut result = PathBuf::new();
    result
        .try_reserve_exact(input.as_os_str().len())
        .map_err(|_| Error::Capacity)?;
    result.push(input);
    Ok(result)
}

pub(crate) fn text(input: &str) -> Result<String, Error> {
    let mut result = String::new();
    result
        .try_reserve_exact(input.len())
        .map_err(|_| Error::Capacity)?;
    result.push_str(input);
    Ok(result)
}

/// Same Unicode replacement boundaries as String::from_utf8_lossy, with one
/// fallible exact request even for invalid input. The native caller caps input.
pub(crate) fn lossy_utf8(input: &[u8]) -> Result<String, Error> {
    let bytes = input
        .utf8_chunks()
        .try_fold(0usize, |n, chunk| {
            n.checked_add(chunk.valid().len())?
                .checked_add(if chunk.invalid().is_empty() { 0 } else { 3 })
        })
        .ok_or(Error::Capacity)?;
    let mut result = String::new();
    result
        .try_reserve_exact(bytes)
        .map_err(|_| Error::Capacity)?;
    for chunk in input.utf8_chunks() {
        result.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            result.push('\u{fffd}');
        }
    }
    Ok(result)
}

pub(crate) fn utf16(input: &[u16]) -> Result<String, Error> {
    let bytes = char::decode_utf16(input.iter().copied()).try_fold(0usize, |n, scalar| {
        n.checked_add(scalar.map_err(|_| Error::InvalidUtf16)?.len_utf8())
            .ok_or(Error::Capacity)
    })?;
    let mut result = String::new();
    result
        .try_reserve_exact(bytes)
        .map_err(|_| Error::Capacity)?;
    for scalar in char::decode_utf16(input.iter().copied()) {
        result.push(scalar.expect("The unchanged UTF-16 slice was validated before reservation"));
    }
    Ok(result)
}

pub(crate) fn terminated_utf16(input: &str) -> Result<Vec<u16>, Error> {
    let units = input
        .encode_utf16()
        .count()
        .checked_add(1)
        .ok_or(Error::Capacity)?;
    let mut result = Vec::new();
    result
        .try_reserve_exact(units)
        .map_err(|_| Error::Capacity)?;
    // The caller can convert to Box<[u16]> without a shrinking allocation.
    if result.capacity() != units {
        return Err(Error::Capacity);
    }
    result.extend(input.encode_utf16());
    result.push(0);
    Ok(result)
}
