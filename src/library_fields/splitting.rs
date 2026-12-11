//! Bounded literal policy shared by settings admission and captured read bases.
use super::invalid;
use serde::Deserialize;
use std::io;

pub const MAX_DELIMITERS: usize = 16;
pub const MAX_DELIMITER_BYTES: usize = 128;
pub const MAX_DELIMITER_CHARS: usize = 32;

pub(crate) fn read_delimiters<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<String>>, D::Error> {
    Vec::<String>::deserialize(d).map(Some)
}
pub fn validate_delimiters(values: &[String]) -> io::Result<()> {
    if values.len() > MAX_DELIMITERS {
        return Err(invalid("Use at most 16 delimiters"));
    }
    for (i, value) in values.iter().enumerate() {
        if value.trim().is_empty()
            || value.len() > MAX_DELIMITER_BYTES
            || value.chars().count() > MAX_DELIMITER_CHARS
            || value.chars().any(char::is_control)
        {
            return Err(invalid(
                "Each delimiter needs 1–32 characters, at most 128 UTF-8 bytes, without controls or only whitespace",
            ));
        }
        if values[..i].contains(value) {
            return Err(invalid("Duplicate delimiter"));
        }
    }
    Ok(())
}
/// Borrowed fragments: never collect an unbounded expanded value list. The
/// caller charges each nonblank fragment and its copied provenance before push.
/// At an equal start offset the longest literal wins, independently of list order.
pub(crate) fn fragments<'a>(
    text: &'a str,
    delimiters: &'a [String],
) -> impl Iterator<Item = &'a str> {
    // Cache each literal's next absolute match. Searching every remaining suffix
    // again makes frequent separators repeatedly scan for absent/later literals.
    // Only matches swallowed by the winning delimiter need another search.
    // The registry admits at most MAX_DELIMITERS nonempty literals beforehand.
    debug_assert!(delimiters.len() <= MAX_DELIMITERS);
    let mut next = [usize::MAX; MAX_DELIMITERS];
    if delimiters.len() > 1 {
        for (slot, delimiter) in next.iter_mut().zip(delimiters) {
            *slot = text.find(delimiter).unwrap_or(usize::MAX);
        }
    }
    let mut rest = Some(0);
    let mut matched = false;
    std::iter::from_fn(move || {
        loop {
            let offset = rest.take()?;
            let current = &text[offset..];
            let found = match delimiters {
                [] => None,
                // The usual one-literal policy needs no match cache.
                [delimiter] => current
                    .find(delimiter)
                    .map(|start| (offset + start, delimiter.len())),
                _ => delimiters
                    .iter()
                    .enumerate()
                    .filter_map(|(i, d)| {
                        if next[i] < offset {
                            next[i] = current.find(d).map_or(usize::MAX, |start| offset + start);
                        }
                        (next[i] != usize::MAX).then_some((next[i], d.len()))
                    })
                    .min_by(|(a, al), (b, bl)| a.cmp(b).then_with(|| bl.cmp(al))),
            };
            let piece = if let Some((start, len)) = found {
                matched = true;
                rest = Some(start + len);
                text[offset..start].trim()
            } else if matched {
                current.trim()
            } else {
                current
            };
            if !piece.trim().is_empty() {
                return Some(piece);
            }
        }
    })
}

#[cfg(test)]
#[path = "../../dev/tests/metadata_splitting.rs"]
mod tests;
